//! Brand logos via BIMI (`default._bimi.<domain>` TXT → SVG URL). Pure parsing; the
//! network side lives in the core.

/// Mailbox providers: their BIMI logo is the provider's, not the person's.
const PERSONAL_PROVIDERS: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "msn.com",
    "yahoo.com",
    "ymail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "aol.com",
    "proton.me",
    "protonmail.com",
    "pm.me",
    "gmx.com",
    "gmx.net",
    "yandex.com",
    "yandex.ru",
    "fastmail.com",
    "zoho.com",
    "hey.com",
    "mail.com",
];

/// The domain whose brand logo represents this sender, if any.
pub fn logo_domain(email: &str) -> Option<String> {
    let domain = email
        .trim()
        .rsplit_once('@')?
        .1
        .trim_end_matches('>')
        .trim()
        .to_ascii_lowercase();
    if domain.is_empty() || !domain.contains('.') || PERSONAL_PROVIDERS.contains(&domain.as_str()) {
        return None;
    }
    Some(domain)
}

/// DNS names to try, most specific first: the sending domain, then its organizational
/// domain (RFC 9091 fallback), e.g. `mail.uber.com` → `uber.com`.
pub fn lookup_names(domain: &str) -> Vec<String> {
    let mut names = vec![format!("default._bimi.{domain}.")];
    if let Some(org) = psl::domain_str(domain)
        && org != domain
    {
        names.push(format!("default._bimi.{org}."));
    }
    names
}

/// Extracts the logo URL from a `v=BIMI1; l=https://…` record. Empty `l=` declines.
pub fn parse_record(txt: &str) -> Option<String> {
    let mut tags = txt.split(';').map(str::trim).filter(|t| !t.is_empty());
    let version = tags.next()?;
    if !version.replace(' ', "").eq_ignore_ascii_case("v=BIMI1") {
        return None;
    }
    tags.find_map(|tag| {
        let (key, value) = tag.split_once('=')?;
        let value = value.trim();
        (key.trim().eq_ignore_ascii_case("l") && value.starts_with("https://"))
            .then(|| value.to_string())
    })
}

/// BIMI logos are SVG Tiny PS, capped at 32 KB by the spec.
pub fn is_acceptable_svg(bytes: &[u8]) -> bool {
    const MAX: usize = 32 * 1024;
    if bytes.is_empty() || bytes.len() > MAX {
        return false;
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    head.contains("<svg") && !head.contains("<script")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_skip_personal_providers() {
        assert_eq!(
            logo_domain("Uber <noreply@Uber.com>").as_deref(),
            Some("uber.com")
        );
        assert_eq!(logo_domain("friend@gmail.com"), None);
        assert_eq!(logo_domain("not-an-email"), None);
    }

    #[test]
    fn falls_back_to_organizational_domain() {
        assert_eq!(
            lookup_names("mail.uber.com"),
            vec!["default._bimi.mail.uber.com.", "default._bimi.uber.com."]
        );
        assert_eq!(lookup_names("bbc.co.uk"), vec!["default._bimi.bbc.co.uk."]);
    }

    #[test]
    fn parses_records() {
        assert_eq!(
            parse_record("v=BIMI1; l=https://x.com/logo.svg; a=https://x.com/vmc.pem").as_deref(),
            Some("https://x.com/logo.svg")
        );
        assert_eq!(parse_record("v=BIMI1; l=;"), None);
        assert_eq!(parse_record("v=spf1 include:x"), None);
        assert_eq!(parse_record("v=BIMI1; l=http://insecure/logo.svg"), None);
    }
}
