//! Sender brand logos: one BIMI lookup per domain, cached in the store so lists never wait on
//! the network after the first sighting. TXT records come from DNS-over-HTTPS so this runs
//! unchanged in the browser.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bolty_model::bimi;
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::engine::now_ms;
use crate::store::{Db, meta};

/// How long a domain without a logo stays negative before we look again.
const MISS_TTL_MS: i64 = 7 * 24 * 3600 * 1000;
const DOH_URL: &str = "https://cloudflare-dns.com/dns-query";
const TXT: u16 = 16;

pub struct LogoCache {
    db: Arc<Db>,
    /// Client for DoH lookups.
    http: reqwest::Client,
    /// Client for sender-controlled logo URLs.
    fetcher: reqwest::Client,
    /// Bounds concurrent lookups during the first sync's burst.
    permits: Semaphore,
    /// One lookup per domain at a time; later callers wait and then read the cache.
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl LogoCache {
    pub fn new(db: Arc<Db>, http: reqwest::Client) -> Self {
        let fetcher = logo_client().unwrap_or_else(|| http.clone());
        Self {
            db,
            http,
            fetcher,
            permits: Semaphore::new(4),
            locks: Mutex::default(),
        }
    }

    /// Cached answer without touching the network: `Some(Some(svg))` hit, `Some(None)` recent
    /// miss, `None` unknown.
    async fn cached(&self, domain: &str) -> Option<Option<Vec<u8>>> {
        let d = domain.to_string();
        match self.db.read(move |c| meta::get_logo(c, &d)).await.ok()?? {
            (Some(svg), _) => Some(Some(svg)),
            (None, checked_at) if now_ms() - checked_at < MISS_TTL_MS => Some(None),
            (None, _) => None,
        }
    }

    /// SVG bytes of the sender's brand logo, fetching it on first sight.
    pub async fn logo(&self, email: &str) -> Option<Vec<u8>> {
        let domain = bimi::logo_domain(email)?;
        if let Some(answer) = self.cached(&domain).await {
            return answer;
        }
        let lock = self
            .locks
            .lock()
            .unwrap()
            .entry(domain.clone())
            .or_default()
            .clone();
        let _guard = lock.lock().await;
        if let Some(answer) = self.cached(&domain).await {
            return answer;
        }
        let _permit = self.permits.acquire().await.ok()?;
        let svg = self.fetch(&domain).await;
        let stored = svg.clone();
        let now = now_ms();
        let _ = self
            .db
            .write(move |tx| meta::set_logo(tx, &domain, stored.as_deref(), now))
            .await;
        svg
    }

    async fn fetch(&self, domain: &str) -> Option<Vec<u8>> {
        for name in bimi::lookup_names(domain) {
            let Some(url) = self
                .txt_records(&name)
                .await
                .iter()
                .find_map(|t| bimi::parse_record(t))
            else {
                continue;
            };
            if !is_public_https(&url) {
                return None;
            }
            let response = self
                .fetcher
                .get(&url)
                .timeout(Duration::from_secs(10))
                .send()
                .await
                .ok()?;
            if !response.status().is_success() {
                return None;
            }
            let bytes = response.bytes().await.ok()?;
            return bimi::is_acceptable_svg(&bytes).then(|| bytes.to_vec());
        }
        None
    }

    async fn txt_records(&self, name: &str) -> Vec<String> {
        #[derive(Deserialize)]
        struct Answer {
            #[serde(rename = "type")]
            kind: u16,
            data: String,
        }
        #[derive(Deserialize)]
        struct Response {
            #[serde(rename = "Answer", default)]
            answer: Vec<Answer>,
        }
        let Ok(mut url) = url::Url::parse(DOH_URL) else {
            return Vec::new();
        };
        url.query_pairs_mut()
            .append_pair("name", name)
            .append_pair("type", "TXT");
        let response = self
            .http
            .get(url)
            .header(reqwest::header::ACCEPT, "application/dns-json")
            .timeout(Duration::from_secs(5))
            .send()
            .await;
        let Ok(response) = response else {
            return Vec::new();
        };
        let Ok(body) = response.json::<Response>().await else {
            return Vec::new();
        };
        body.answer
            .into_iter()
            .filter(|a| a.kind == TXT)
            .map(|a| txt_data(&a.data))
            .collect()
    }
}

/// A BIMI URL is chosen by the sender, so it must be https to a public hostname.
fn is_public_https(url: &str) -> bool {
    let Ok(url) = url::Url::parse(url) else {
        return false;
    };
    let Some(url::Host::Domain(host)) = url.host() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    url.scheme() == "https"
        && matches!(url.port(), None | Some(443))
        && host.contains('.')
        && !["localhost", "local", "internal", "lan", "home", "corp"]
            .iter()
            .any(|s| host.rsplit('.').next() == Some(s))
}

/// Native hosts re-check every redirect hop and every resolved address; the browser's own
/// fetch sandbox covers the web build.
#[cfg(not(target_arch = "wasm32"))]
fn logo_client() -> Option<reqwest::Client> {
    use reqwest::redirect::Policy;
    reqwest::Client::builder()
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() < 3 && is_public_https(attempt.url().as_str()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .dns_resolver(Arc::new(PublicOnly))
        .connect_timeout(Duration::from_secs(10))
        .user_agent(concat!("Bolty/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()
}

#[cfg(target_arch = "wasm32")]
fn logo_client() -> Option<reqwest::Client> {
    None
}

/// Resolves normally, then drops loopback, private and link-local addresses.
#[cfg(not(target_arch = "wasm32"))]
struct PublicOnly;

#[cfg(not(target_arch = "wasm32"))]
impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|a| is_public_ip(a.ip()))
                .collect();
            if addrs.is_empty() {
                return Err("host resolves to no public address".into());
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn is_public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_unspecified()
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || o[0] >= 240)
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public_ip(IpAddr::V4(v4)),
            None => {
                let first = v6.segments()[0];
                !(v6.is_unspecified()
                    || v6.is_loopback()
                    || v6.is_multicast()
                    || (first & 0xfe00) == 0xfc00
                    || (first & 0xffc0) == 0xfe80)
            }
        },
    }
}

/// DoH renders a TXT record as one or more quoted strings; the record is their concatenation.
fn txt_data(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let (mut quoted, mut escaped) = (false, false);
    for c in raw.chars() {
        match (quoted, escaped, c) {
            (true, true, _) => {
                out.push(c);
                escaped = false;
            }
            (true, false, '\\') => escaped = true,
            (_, false, '"') => quoted = !quoted,
            (true, false, _) => out.push(c),
            (false, _, _) => {}
        }
    }
    if out.is_empty() && !raw.contains('"') {
        raw.to_string()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{is_public_https, txt_data};

    #[test]
    fn rejects_non_public_logo_urls() {
        assert!(is_public_https("https://example.com/logo.svg"));
        assert!(!is_public_https("http://example.com/logo.svg"));
        assert!(!is_public_https("https://127.0.0.1/logo.svg"));
        assert!(!is_public_https("https://[::1]/logo.svg"));
        assert!(!is_public_https("https://10.0.0.5/logo.svg"));
        assert!(!is_public_https("https://localhost/logo.svg"));
        assert!(!is_public_https("https://printer.local/logo.svg"));
        assert!(!is_public_https("https://intranet/logo.svg"));
        assert!(!is_public_https("https://example.com:8443/logo.svg"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn classifies_ip_ranges() {
        use super::is_public_ip;
        let ip = |s: &str| s.parse().unwrap();
        assert!(is_public_ip(ip("93.184.216.34")));
        assert!(is_public_ip(ip("2606:4700::1111")));
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "172.16.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!is_public_ip(ip(private)), "{private}");
        }
    }

    #[test]
    fn joins_quoted_txt_strings() {
        assert_eq!(
            txt_data(r#""v=BIMI1; l=https://a.example/" "logo.svg""#),
            "v=BIMI1; l=https://a.example/logo.svg"
        );
        assert_eq!(txt_data(r#""say \"hi\"""#), r#"say "hi""#);
        assert_eq!(txt_data("v=BIMI1;"), "v=BIMI1;");
    }
}
