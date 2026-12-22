pub(crate) fn is_plain(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    !matches!(name, "" | "." | "..") && name.chars().all(plain)
}

pub(crate) fn parts_of_a_link(url: &str) -> Option<Vec<&str>> {
    let path = url.strip_prefix("https://github.com/")?;
    let path = path.split(['?', '#']).next()?;
    Some(path.trim_end_matches('/').split('/').collect())
}

pub fn without_a_user(remote: &str) -> &str {
    const KNOWN: [&str; 6] = ["https", "http", "ssh", "git", "git+ssh", "ssh+git"];
    let (rest, ends_a_host): (_, &[char]) = match remote.split_once("://") {
        Some((scheme, rest)) if KNOWN.contains(&&*scheme.to_ascii_lowercase()) => {
            (rest, &['/', '?', '#', '\\'])
        }
        Some(_) => return remote,
        None => (remote, &['/', ':', '\\']),
    };
    match rest.split_once('@') {
        Some((user, host)) if !user.contains(ends_a_host) => host,
        _ => rest,
    }
}

const OVER_THE_WEB: [&str; 2] = ["https", "http"];

pub fn web_address(remote: &str) -> Option<String> {
    let remote = remote.trim().split(['?', '#']).next()?;
    if remote.matches('@').count() > 1 {
        return None;
    }
    let scheme = remote.split_once("://").map(|(scheme, _)| scheme);
    let scheme = scheme.map(str::to_ascii_lowercase);
    let web = scheme.as_deref().filter(|its| OVER_THE_WEB.contains(its));
    let place = without_a_user(remote);
    let (host, path) = match scheme.as_deref() {
        Some("https" | "http" | "ssh" | "git" | "git+ssh" | "ssh+git") => place.split_once('/')?,
        Some(_) => return None,
        None => place.split_once(':')?,
    };
    let (host, port) = match host.split_once(':') {
        Some((host, port)) => (host, Some(port.parse::<u16>().ok()?)),
        None => (host, None),
    };
    let is_in_a_host = |b: u8| b.is_ascii_alphanumeric() || b"-.".contains(&b);
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let is_a_part = |part: &str| {
        let is_plain = |c: char| !c.is_whitespace() && !c.is_control() && !"\\@:".contains(c);
        !matches!(part, "" | "." | "..") && part.chars().all(is_plain)
    };
    if !host.contains('.') || !host.bytes().all(is_in_a_host) || !path.split('/').all(is_a_part) {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let port = port.filter(|_| web.is_some());
    let port = port.map(|port| format!(":{port}")).unwrap_or_default();
    Some(format!("{}://{host}{port}/{path}", web.unwrap_or("https")))
}

pub fn github_repository(remote: &str) -> Option<String> {
    let remote = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    let (host, path) = without_a_user(remote).split_once(['/', ':'])?;
    let (owner, name) = path.split_once('/')?;
    let is_there = host.eq_ignore_ascii_case("github.com") && is_plain(owner) && is_plain(name);
    is_there.then(|| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn however_its_cloned_a_repository_has_one_address() {
        for remote in [
            "https://github.com/acme/api.git",
            "https://github.com/acme/api/",
            "https://dana:secret@github.com/acme/api.git",
            "https://secret@GitHub.com/acme/api?token=secret",
            "https://github.com/acme/api?from=a@b@c",
            "git@github.com:acme/api.git",
            "ssh://git@github.com:22/acme/api.git",
            "git+ssh://git@github.com/acme/api",
        ] {
            let its = web_address(remote);
            assert_eq!(
                its.as_deref(),
                Some("https://github.com/acme/api"),
                "{remote}"
            );
        }
        let own = web_address("http://git.acme.dev:8080/shop/web/api.git").unwrap();
        assert_eq!(own, "http://git.acme.dev:8080/shop/web/api");
        assert_eq!(web_address(&own), Some(own));
    }

    #[test]
    fn what_isnt_an_address_for_everyone_or_is_unclear_has_none() {
        for remote in [
            "",
            "/srv/api.git",
            "../api.git",
            "file:///srv/api.git",
            "work:acme/api.git",
            "C:\\code\\api",
            "https://github.com",
            "https://github.com/../orders",
            "https://github.com/acme/a pi",
            "https://a@b:secret@github.com/acme/api",
            "https://a/b:secret@github.com/acme/api",
            "ssh://dana@x.secret:y@github.com/acme/api",
            "ssh://dana@secret.x@github.com:22/acme/api",
            "ssh://git@github.com:secret/acme/api",
            "ssh://git@github.com:22:33/acme/api",
            "https://github.com:/acme/api",
            "https://github.com:99999/acme/api",
            "dana.x:secret@github.com:acme/api",
            "dana@secret.x@github.com:acme/api",
            "ext::sh -c secret",
        ] {
            assert_eq!(web_address(remote), None, "{remote}");
        }
    }

    #[test]
    fn a_remote_on_github_names_its_repository() {
        for remote in [
            "https://github.com/acme/api.git",
            "git@github.com:acme/api.git",
            "ssh://git@github.com/acme/api",
            "ssh+git://git@github.com/acme/api",
            "git+ssh://git@github.com/acme/api",
            "https://dana:secret@github.com/acme/api/",
        ] {
            assert_eq!(
                github_repository(remote).as_deref(),
                Some("acme/api"),
                "{remote}"
            );
        }
        for other in [
            "git@gitlab.com:acme/api.git",
            "/srv/api.git",
            "https://github.com/acme",
            "https://github.com/../orders",
            "https://github.com/acme/..",
            "http://evil.example/x@github.com/acme/web",
            "https://evil.example?x@github.com/acme/web",
            "https://evil.example#@github.com/acme/web",
            "https://evil.example\\@github.com/acme/web",
            "https://x@evil.example@github.com/acme/web",
            "evil.example:x@github.com/acme/web",
            "evil.example/x@github.com/acme/web",
            "file://github.com/acme/web",
            "ext::https://github.com/acme/web",
        ] {
            assert_eq!(github_repository(other), None, "{other}");
        }
    }
}
