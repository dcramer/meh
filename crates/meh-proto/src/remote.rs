use std::{fmt, num::NonZeroU16, str::FromStr};

const GITHUB: &str = "github.com";
const ON_GITHUB: &str = "https://github.com/";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Repository {
    host: Option<String>,
    path: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
#[error("that isn't a repository, such as acme/api")]
pub struct NotARepository;

impl Repository {
    pub fn on_github(&self) -> Option<(&str, &str)> {
        match (&self.host, &self.path[..]) {
            (None, [owner, name]) => Some((owner, name)),
            _ => None,
        }
    }

    pub fn is_at_the_host_of(&self, other: &Self) -> bool {
        self.host == other.host
    }
}

impl fmt::Display for Repository {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(host) = &self.host {
            write!(f, "{host}/")?;
        }
        f.write_str(&self.path.join("/"))
    }
}

impl FromStr for Repository {
    type Err = NotARepository;

    fn from_str(text: &str) -> Result<Self, NotARepository> {
        let parts: Vec<_> = text.split('/').collect();
        let (host, path) = match &parts[..] {
            [host, path @ ..] if path.len() > 1 => (*host, path),
            path => (GITHUB, path),
        };
        let is_on_github = host.eq_ignore_ascii_case(GITHUB);
        let is_whole = match is_on_github {
            true => path.len() == 2,
            false => is_a_host(host),
        };
        if !is_whole || !path.iter().all(|part| is_plain(part)) {
            return Err(NotARepository);
        }
        let path = path.iter();
        Ok(match is_on_github {
            true => Self {
                host: None,
                path: path.map(|part| part.to_ascii_lowercase()).collect(),
            },
            false => Self {
                host: Some(host.to_ascii_lowercase()),
                path: path.map(|part| (*part).to_owned()).collect(),
            },
        })
    }
}

fn is_a_host(text: &str) -> bool {
    let (name, port) = match text.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (text, None),
    };
    let is_in_a_name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    let is_a_label = |label: &str| {
        let has_its_ends = !label.is_empty() && !label.starts_with('-') && !label.ends_with('-');
        has_its_ends && label.bytes().all(is_in_a_name)
    };
    let is_a_port = |port: &str| {
        let its = port.parse::<NonZeroU16>();
        its.is_ok_and(|its| its.to_string() == port)
    };
    let is_a_name = name.contains('.') && name.split('.').all(is_a_label);
    is_a_name && !name.eq_ignore_ascii_case(GITHUB) && port.is_none_or(is_a_port)
}

pub(crate) fn is_plain(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    !matches!(name, "" | "." | "..") && name.chars().all(plain)
}

pub(crate) fn parts_of_a_link(url: &str) -> Option<Vec<&str>> {
    let path = url.strip_prefix(ON_GITHUB)?;
    let path = path.split(['?', '#']).next()?;
    Some(path.trim_end_matches('/').split('/').collect())
}

pub(crate) fn site_of(link: &str) -> String {
    if link.is_empty() {
        return ON_GITHUB.to_owned();
    }
    let its = link.split_once("://").and_then(|(scheme, rest)| {
        let host = rest.find('/').filter(|end| *end > 0)?;
        link.get(..=scheme.len() + "://".len() + host)
    });
    its.unwrap_or_default().to_ascii_lowercase()
}

pub fn are_at_one_site(one: &str, other: &str) -> bool {
    site_of(one) == site_of(other)
}

pub fn is_on_github(link: &str) -> bool {
    site_of(link) == ON_GITHUB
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
    fn a_link_says_at_which_site_it_is() {
        for (link, site) in [
            ("https://github.com/acme/api/pull/7", "https://github.com/"),
            ("https://Git.acme.dev:84/A/b", "https://git.acme.dev:84/"),
            ("https://github.com", ""),
            ("file:///srv/api", ""),
            ("acme/api", ""),
            ("", "https://github.com/"),
        ] {
            assert_eq!(site_of(link), site, "{link}");
        }
        assert!(is_on_github("https://GitHub.com/acme/api/pull/7"));
        assert!(is_on_github(""), "it's from before links were kept");
        assert!(!is_on_github("https://github.com.evil.example/a/b"));
    }

    #[test]
    fn a_repository_says_its_host_unless_thats_github() {
        let is = |text: &str| text.parse::<Repository>().unwrap();
        for text in ["Acme/API", "github.com/acme/api", "GitHub.com/Acme/api"] {
            assert_eq!(is(text).to_string(), "acme/api", "{text}");
            assert_eq!(is(text).on_github(), Some(("acme", "api")), "{text}");
        }
        for (text, its) in [
            ("git.acme.dev/acme/api", "git.acme.dev/acme/api"),
            ("Git.Acme.dev/Group/team/API", "git.acme.dev/Group/team/API"),
            ("git.acme.dev:8443/acme/api", "git.acme.dev:8443/acme/api"),
        ] {
            assert_eq!(is(text).to_string(), its);
            assert_eq!(is(text).on_github(), None, "{text}");
            assert_eq!(is(its), is(text));
        }
        assert_ne!(is("git.acme.dev/acme/api"), is("git.acme.dev/Acme/api"));
        assert_ne!(
            is("git.acme.dev/acme/api"),
            is("git.acme.dev:8443/acme/api")
        );
        assert!(is("acme/web") < is("acme-tools/api"), "by owner, then name");
        assert!(is("git.acme.dev/a/b").is_at_the_host_of(&is("git.acme.dev/c/d")));
        assert!(!is("git.acme.dev/acme/api").is_at_the_host_of(&is("acme/api")));
        for no in [
            "",
            "acme",
            "/api",
            "acme/",
            "acme/a b",
            "../orders",
            "github.com/acme/api/more",
            "acme/api/more",
            "git.acme.dev/acme/..",
            "git.acme.dev/acme//api",
            "git.acme.dev/acme/api/",
            "git..dev/acme/api",
            "../acme/api",
            "git.acme.dev:/acme/api",
            "git.acme.dev:080/acme/api",
            "git.acme.dev:0/acme/api",
            "github.com:443/acme/api",
            "git.-acme.dev/acme/api",
            "git.acme.dev:99999/acme/api",
            "dana@git.acme.dev/acme/api",
            "https://git.acme.dev/acme/api",
        ] {
            assert!(no.parse::<Repository>().is_err(), "{no}");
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
