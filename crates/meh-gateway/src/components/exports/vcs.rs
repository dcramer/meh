use meh_proto::remote::web_address;

const PROVIDERS: [(&str, &str); 4] = [
    ("bitbucket.org", "bitbucket"),
    ("gitea.com", "gitea"),
    ("github.com", "github"),
    ("gitlab.com", "gitlab"),
];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Repository {
    pub(super) url: String,
    pub(super) name: String,
    pub(super) owner: Option<String>,
    pub(super) provider: Option<&'static str>,
}

pub(super) fn repository(address: &str) -> Option<Repository> {
    let url = web_address(address)?;
    let (_, place) = url.split_once("://")?;
    let (host, path) = place.split_once('/')?;
    let (owner, name) = match path.rsplit_once('/') {
        Some((owner, name)) => (Some(owner.to_owned()), name),
        None => (None, path),
    };
    let provider = PROVIDERS.iter().find(|(its, _)| *its == host);
    Some(Repository {
        name: name.to_owned(),
        owner,
        provider: provider.map(|(_, name)| *name),
        url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_says_whose_repository_it_is_and_where() {
        let of = |address: &str| {
            let its = repository(address).unwrap();
            assert_eq!(its.url, address);
            (its.name, its.owner, its.provider)
        };
        let its = |name: &str, owner: &str, at| (name.to_owned(), Some(owner.to_owned()), at);
        let on_github = of("https://github.com/acme/api");
        assert_eq!(on_github, its("api", "acme", Some("github")));
        let own = of("http://git.acme.dev:8080/shop/web/api");
        assert_eq!(own, its("api", "shop/web", None));
        assert_eq!(repository("https://a@b@github.com/acme/api"), None);
    }
}
