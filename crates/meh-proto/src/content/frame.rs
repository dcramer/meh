pub fn policy(domains: &[String]) -> String {
    let domains: Vec<_> = domains
        .iter()
        .filter(|domain| is_domain(domain))
        .map(String::as_str)
        .collect();
    let allowed = domains.join(" ");
    let also = if allowed.is_empty() {
        String::new()
    } else {
        format!(" {allowed}")
    };
    let connect = if allowed.is_empty() {
        "'none'"
    } else {
        &allowed
    };
    [
        "default-src 'none'".to_owned(),
        format!("script-src 'unsafe-inline'{also}"),
        format!("style-src 'unsafe-inline'{also}"),
        format!("img-src data: blob:{also}"),
        format!("media-src data: blob:{also}"),
        format!("font-src data:{also}"),
        format!("connect-src {connect}"),
        "frame-src 'none'".to_owned(),
        "form-action 'none'".to_owned(),
        "base-uri 'none'".to_owned(),
        "sandbox allow-scripts allow-forms".to_owned(),
    ]
    .join("; ")
}

const NEVER_OUTSIDE: [&str; 3] = ["localhost", "local", "internal"];

pub fn is_only_nearby(name: &str) -> bool {
    let name = name.trim_end_matches('.');
    let last = name.rsplit_once('.').map(|(_, last)| last);
    last.is_none_or(|last| NEVER_OUTSIDE.contains(&last))
}

pub fn is_domain(domain: &str) -> bool {
    let lower = domain.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("wss://"))
    else {
        return false;
    };
    let rest = rest.strip_prefix("*.").unwrap_or(rest);
    let (host, port) = rest
        .split_once(':')
        .map_or((rest, None), |(host, port)| (host, Some(port)));
    let label = |label: &str| {
        !label.is_empty()
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    let is_a_number = |host: &str| host.rsplit('.').next().is_some_and(starts_with_a_digit);
    !is_only_nearby(host)
        && !is_a_number(host)
        && host.split('.').all(label)
        && port.is_none_or(|port| {
            (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit())
        })
}

fn starts_with_a_digit(label: &str) -> bool {
    label.starts_with(|first: char| first.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_secure_addresses_count() {
        for good in [
            "https://api.acme.dev",
            "wss://a.b:443",
            "https://*.acme.dev",
        ] {
            assert!(is_domain(good), "{good}");
        }
        for bad in [
            "http://acme.dev",
            "https://acme.dev; script-src *",
            "https://localhost",
            "https://a.b/path",
            "*",
            "https://*",
            "https://a..b",
            "https://a.b:",
            "https://192.168.1.1",
            "https://0x7f.0.0.0x1",
            "https://nas.local",
            "https://metadata.google.internal",
            "https://app.localhost",
            "'unsafe-eval'",
        ] {
            assert!(!is_domain(bad), "{bad}");
        }
    }

    #[test]
    fn a_frame_with_no_domains_reaches_nothing() {
        let policy = policy(&["https://x.dev; connect-src *".into()]);
        assert!(policy.contains("connect-src 'none'"), "{policy}");
        assert!(policy.contains("sandbox allow-scripts allow-forms"));
        assert!(!policy.contains("allow-same-origin"));
        assert!(super::policy(&["https://x.dev".into()]).contains("connect-src https://x.dev;"));
    }
}
