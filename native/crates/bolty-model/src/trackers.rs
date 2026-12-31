//! Recognizes the invisible images that tell a sender when and where their mail was opened.

/// (name shown to the user, host suffix, text the path must contain). An empty host matches any,
/// and an empty name goes by the host.
const KNOWN: &[(&str, &str, &str)] = &[
    ("ActiveCampaign", "activehosted.com", "/lt.php"),
    ("ActiveCampaign", "", "/lt.php?nl="),
    ("Amazon SES", "awstrack.me", "/i0/"),
    ("Apollo", "apollo.io", "/open"),
    ("Bananatag", "bl-1.com", ""),
    ("beehiiv", "beehiiv.com", "/open"),
    ("Boomerang", "boomeranggmail.com", "/open"),
    ("Braze", "", "/open.gif?"),
    ("Campaign Monitor", "createsend.com", "/o.gif"),
    ("Campaign Monitor", "", "/t/o.gif"),
    ("Cirrus Insight", "tracking.cirrusinsight.com", ""),
    ("Close", "close.com", "/email_opened/"),
    ("Constant Contact", "constantcontact.com", "/on.jsp"),
    ("ConvertKit", "convertkit-mail.com", "/o/"),
    ("ConvertKit", "convertkit-mail2.com", "/o/"),
    ("ConvertKit", "convertkit-mail3.com", "/o/"),
    ("ConvertKit", "convertkit-mail4.com", "/o/"),
    ("Customer.io", "customeriomail.com", "/e/o/"),
    ("Customer.io", "customer.io", "/e/o/"),
    ("Facebook", "facebook.com", "email_open_log_pic"),
    ("Front", "app.frontapp.com", "/seen"),
    ("Gem", "gem.com", "/open"),
    ("GetNotify", "getnotify.com", ""),
    ("GetResponse", "getresponse.com", "/open.html"),
    ("Google Analytics", "google-analytics.com", "/collect"),
    ("HubSpot", "track.hubspot.com", ""),
    ("HubSpot", "hubspotemail.net", "/o"),
    ("HubSpot", "hubspotlinks.com", "/cto"),
    ("HubSpot", "", "/e3t/cto/"),
    ("HubSpot", "sidekickopen", ""),
    ("Intercom", "via.intercom.io", "/o"),
    ("Intercom", "intercom-mail.com", "/via/o"),
    ("Iterable", "iterable.com", "/e/eo"),
    ("Klaviyo", "klaviyomail.com", "/open"),
    ("Klaviyo", "", "trk.klaviyo"),
    ("LinkedIn", "linkedin.com", "/emimp/"),
    ("Litmus", "emltrk.com", ""),
    ("Mailchimp", "list-manage.com", "/track/open"),
    ("Mailchimp", "mandrillapp.com", "/track/open"),
    ("MailerLite", "mlsend.com", "/o/"),
    ("Mailgun", "mailgun.org", "/o/"),
    ("Mailjet", "mjt.lu", "/oo/"),
    ("Mailtrack", "mailtrack.io", ""),
    ("Mailtrack", "mltrk.io", ""),
    ("Mixmax", "mixmax.com", "/track"),
    ("Mixmax", "email.mixmax.com", "/e/o"),
    ("Outreach", "outreach.io", "/t/"),
    ("Pipedrive", "pipedrive", "/open"),
    ("Postmark", "pstmrk.it", "/open"),
    ("Salesforce", "", "/servlet/servlet.imageserver"),
    ("Salesforce", "exct.net", "/open.aspx"),
    ("Salesforce", "", "/open.aspx?"),
    ("Salesloft", "salesloft.com", "/t/"),
    ("SendGrid", "", "/wf/open"),
    ("Sendinblue", "sendibt", "/tr/op"),
    ("Brevo", "", "/tr/op/"),
    ("Streak", "mailfoogae.appspot.com", ""),
    ("Substack", "substack.com", "/o/"),
    ("Superhuman", "r.superhuman.com", ""),
    ("Yesware", "t.yesware.com", ""),
    ("Zendesk Sell", "futuresimple.com", "/open"),
    // The same software on a sender's own domain.
    ("", "", "/track/open"),
    ("", "", "/open.php?"),
    ("", "", "/email/open/"),
    ("", "", "/open-tracking/"),
];

/// Bolty's own open pixel (`bolty-relay`), kept out of the reader and out of quotes.
pub const OPEN_PATH: &str = "/o/bolty/";

fn host_and_path(url: &str) -> Option<(String, String)> {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .or_else(|| lower.strip_prefix("//"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].rsplit('@').next().unwrap_or_default();
    let host = host.split(':').next().unwrap_or_default();
    (!host.is_empty()).then(|| (host.to_string(), rest[end..].to_string()))
}

pub fn is_remote(url: &str) -> bool {
    host_and_path(url).is_some()
}

pub fn is_own_pixel(url: &str) -> bool {
    host_and_path(url).is_some_and(|(_, path)| path.starts_with(OPEN_PATH))
}

/// The open token in mail this app sent with view tracking on.
pub fn own_token(html: &str) -> Option<&str> {
    let rest = &html[html.find(OPEN_PATH)? + OPEN_PATH.len()..];
    let token = &rest[..rest.find(".gif")?];
    let valid = (16..=64).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    valid.then_some(token)
}

/// The service behind a URL that is only ever used to report opens; empty when only its shape is
/// known.
fn known(url: &str) -> Option<&'static str> {
    let (host, path) = host_and_path(url)?;
    let on_host = |suffix: &str| {
        suffix.is_empty()
            || host == suffix
            || host
                .strip_suffix(suffix)
                .is_some_and(|rest| rest.ends_with('.'))
            // Entries without a dot name a family of hosts (`sidekickopen45.com`).
            || (!suffix.contains('.') && host.contains(suffix))
    };
    KNOWN
        .iter()
        .find(|(_, suffix, needle)| on_host(suffix) && path.contains(needle))
        .map(|(name, _, _)| *name)
}

pub fn is_known_tracker(url: &str) -> bool {
    known(url).is_some()
}

/// What to call the tracker at `url`: its service, or the site it reports to.
pub fn tracker_name(url: &str) -> String {
    if let Some(name) = known(url).filter(|name| !name.is_empty()) {
        return name.to_string();
    }
    let host = host_and_path(url).map(|(host, _)| host).unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_known_services_and_falls_back_to_the_host() {
        for (url, name) in [
            ("https://u1.ct.sendgrid.net/wf/open?upn=x", "SendGrid"),
            ("https://news.brand.com/wf/open?upn=x", "SendGrid"),
            (
                "http://x.us1.list-manage.com/track/open.php?u=1",
                "Mailchimp",
            ),
            ("https://abc.r.us-east-1.awstrack.me/I0/01/x", "Amazon SES"),
            ("//t.sidekickopen45.com/Cto/x", "HubSpot"),
            ("https://mailtrack.io/trace/mail/x.png", "Mailtrack"),
            ("https://www.pixels.example/p.gif", "pixels.example"),
            (
                "https://news.shop.example/track/open.php?u=1",
                "news.shop.example",
            ),
        ] {
            assert_eq!(tracker_name(url), name, "{url}");
        }
    }

    #[test]
    fn ordinary_images_are_not_trackers() {
        for url in [
            "https://cdn.brand.com/hero.png",
            "https://notmailtrack.io/logo.png",
            "https://media.licdn.com/dms/image/x",
            "https://substackcdn.com/image/fetch/x.png",
            "cid:logo",
            "data:image/gif;base64,R0",
        ] {
            assert!(!is_known_tracker(url), "{url}");
        }
    }

    #[test]
    fn finds_its_own_token() {
        let html = r#"<p>Hi</p><img src="https://relay.example/o/bolty/0123456789abcdef0123.gif" width="1">"#;
        assert_eq!(own_token(html), Some("0123456789abcdef0123"));
        assert_eq!(own_token("<p>/o/bolty/ is where</p>"), None);
        assert_eq!(own_token(r#"/o/bolty/<b>.gif"#), None);
    }
}
