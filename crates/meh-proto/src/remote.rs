pub(crate) fn is_plain(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    !matches!(name, "" | "." | "..") && name.chars().all(plain)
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
