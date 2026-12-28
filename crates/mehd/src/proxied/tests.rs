use super::*;
use proptest::{collection::vec, option, prelude::*, sample::select};

fn whole(host: &str, usual: u16) -> Option<(String, u16)> {
    let host = host.to_ascii_lowercase();
    match host
        .rsplit_once(':')
        .filter(|(_, port)| !port.ends_with(']'))
    {
        Some((host, port)) => Some((host.to_owned(), port.parse().ok()?)),
        None => Some((host, usual)),
    }
}

const HOSTS: [&str; 11] = [
    "[::1]",
    "[::1]:80",
    "acme.dev",
    "ACME.dev",
    "acme.dev:80",
    "acme.dev:443",
    "acme.dev:",
    "acme.dev.",
    "evil.dev",
    "you@acme.dev",
    "acme.dev@evil.dev",
];

#[derive(Clone, Copy, Debug)]
enum How {
    OfAProxy,
    Within,
    OverASocket,
}

proptest! {
    #![proptest_config(meh_testing::proptest_config(256))]

    #[test]
    fn a_request_leads_to_the_one_host_that_all_of_it_names(
        how in select(vec![How::OfAProxy, How::Within, How::OverASocket]),
        method in select(vec!["GET", "POST", "CONNECT"]),
        scheme in select(vec!["http", "https"]),
        address in option::of(select(HOSTS.to_vec())),
        hosts in vec(select(HOSTS.to_vec()), 0..3),
        length in option::of(select(vec!["0", "9"])),
    ) {
        let uri = match address {
            None => "/a".to_owned(),
            Some(host) if method == "CONNECT" => host.to_owned(),
            Some(host) => format!("{scheme}://{host}/a"),
        };
        let mut request = Request::builder().method(method).uri(uri);
        for host in &hosts {
            request = request.header(HOST, *host);
        }
        if let Some(length) = length {
            request = request.header(CONTENT_LENGTH, length);
        }
        let Ok(request) = request.body(()) else {
            return Ok(());
        };
        let asked = match how {
            How::OfAProxy => Asked::OfAProxy,
            How::Within => Asked::Within("acme.dev"),
            How::OverASocket => Asked::OverASocket,
        };
        let Ok(to) = Target::of(&request, asked) else {
            return Ok(());
        };
        let to_there = Some((to.host.clone(), to.port));
        let usual = if to.is_encrypted { 443 } else { 80 };
        if let Some(named) = address {
            prop_assert_eq!(whole(named, usual), to_there.clone());
        }
        for named in &hosts {
            prop_assert_eq!(whole(named, to.port), to_there.clone());
        }
        prop_assert!(hosts.len() < 2 && !to.host.contains('@') && !to.host.is_empty());
        if matches!(how, How::Within) {
            prop_assert_eq!(to_there, Some(("acme.dev".to_owned(), 80)));
        }
        if method == "CONNECT" {
            prop_assert!(matches!(how, How::OfAProxy) && length != Some("9"));
        }
    }
}

#[test]
fn what_people_use_is_understood() {
    let to = |asked, method: &str, uri: &str, host: Option<&str>| {
        let mut request = Request::builder().method(method).uri(uri);
        if let Some(host) = host {
            request = request.header(HOST, host);
        }
        let to = Target::of(&request.body(()).unwrap(), asked)?;
        let scheme = if to.is_encrypted { "https" } else { "http" };
        Ok::<_, &str>(format!("{scheme}://{}:{}", to.host, to.port))
    };
    use Asked::{OfAProxy, OverASocket, Within};
    let plain = Ok("http://acme.dev:80".to_owned());
    let host = Some("acme.dev");
    assert_eq!(to(OfAProxy, "GET", "http://ACME.dev/a", host), plain);
    assert_eq!(to(OfAProxy, "GET", "http://acme.dev/a", None), plain);
    assert_eq!(to(Within("acme.dev"), "GET", "/a", host), plain);
    let encrypted = Ok("https://acme.dev:443".to_owned());
    assert_eq!(to(OfAProxy, "GET", "https://acme.dev/a", host), encrypted);
    assert_eq!(to(OverASocket, "GET", "/a", host), encrypted);
    let tunnel = Ok("http://acme.dev:443".to_owned());
    for host in [host, Some("acme.dev:443"), None] {
        assert_eq!(to(OfAProxy, "CONNECT", "acme.dev:443", host), tunnel);
    }
    let six = Ok("http://[::1]:8080".to_owned());
    assert_eq!(
        to(OfAProxy, "GET", "http://[::1]:8080/", Some("[::1]:8080")),
        six
    );
    let evil = Some("evil.dev");
    assert_eq!(
        to(OfAProxy, "GET", "http://acme.dev/a", evil),
        Err(TWO_HOSTS)
    );
    assert_eq!(to(Within("acme.dev"), "GET", "/a", evil), Err(TWO_HOSTS));
    assert_eq!(to(OfAProxy, "GET", "/a", host), Err(NAMES_NO_HOST));
    assert_eq!(to(OverASocket, "GET", "/a", None), Err(NAMES_NO_HOST));
    assert_eq!(to(OverASocket, "CONNECT", "acme.dev:443", host), Err(ODD));
}
