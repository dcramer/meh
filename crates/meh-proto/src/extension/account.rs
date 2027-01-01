use super::{Commands, Service, manifest_compat::account_once_saved, with_its_place};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const LONGEST: usize = 500;
const LONGEST_WORD: usize = 40;
const LONGEST_HOST: usize = 253;
const LONGEST_LABEL: usize = 63;
const MOST_SCOPES: usize = 100;
pub(super) const MOST_HOSTS: usize = 16;
const BASIC: &str = "Basic ";
const NEVER_PUBLIC: [&str; 4] = ["localhost", "local", "internal", "arpa"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Said")]
pub struct Account {
    authorize: String,
    token: String,
    client: String,
    scopes: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revoke: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resource: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    who: Option<Who>,
    hosts: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Who {
    url: String,
    pointer: String,
}

impl Who {
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn is_in<'a>(&self, answer: &'a Value) -> Option<&'a str> {
        let who = answer.pointer(&self.pointer)?.as_str()?;
        Some(who).filter(|who| !who.trim().is_empty())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "Account"))]
pub(super) struct Said {
    authorize: String,
    token: String,
    client: String,
    #[serde(default)]
    scopes: BTreeSet<String>,
    #[serde(default)]
    revoke: Option<String>,
    #[serde(default)]
    resource: Option<String>,
    #[serde(default)]
    who: Option<Who>,
    hosts: BTreeMap<String, String>,
}

impl TryFrom<Said> for Account {
    type Error = String;

    fn try_from(said: Said) -> Result<Self, String> {
        let Said {
            authorize,
            token,
            client,
            scopes,
            revoke,
            resource,
            who,
            hosts,
        } = said;
        let refused = |why: &str| Err(format!("account: {why}"));
        let at = |what: &str, why: String| format!("account: {what} {why}");
        let signs_in_at = host_of(&authorize).map_err(|why| at("authorize", why))?;
        if signs_in_at != host_of(&token).map_err(|why| at("token", why))? {
            return refused("authorize and token need the same host");
        }
        if let Some(revoke) = &revoke
            && signs_in_at != host_of(revoke).map_err(|why| at("revoke", why))?
        {
            return refused("revoke and token need the same host");
        }
        if !is_plain(&client) {
            return refused("client can't be sent");
        }
        let is_scope = |scope: &String| !scope.is_empty() && is_plain(scope);
        if scopes.len() > MOST_SCOPES || !scopes.iter().all(is_scope) {
            return refused("a scope can't have spaces, and there can be 100");
        }
        if hosts.is_empty() || hosts.len() > MOST_HOSTS {
            return refused("hosts says who gets the sign-in: 1 to 16");
        }
        if let Some(host) = hosts.keys().find(|host| !is_public_host(host)) {
            return Err(format!("account: {host} isn't a whole public name"));
        }
        if let Some(word) = hosts
            .values()
            .find(|word| !is_word(word) && name_in(word).is_none())
        {
            return Err(format!("account: {word:?} can't come before a token"));
        }
        if let Some(resource) = &resource {
            let host = host_of(resource).map_err(|why| at("resource", why))?;
            if *resource != format!("https://{host}") {
                return refused("resource is only https:// and a host");
            }
            if !hosts.keys().eq([host]) {
                return refused("with a resource, hosts has only its host");
            }
        }
        if let Some(Who { url, pointer }) = &who {
            let host = host_of(url).map_err(|why| at("who", why))?;
            if !hosts.contains_key(host) {
                return refused("who isn't on one of its hosts");
            }
            if !pointer.starts_with('/') || !is_plain(pointer) {
                return refused("who needs a place in the answer, such as /login");
            }
        }
        Ok(Self {
            authorize,
            token,
            client,
            scopes,
            revoke,
            resource,
            who,
            hosts,
        })
    }
}

#[derive(Deserialize)]
#[serde(try_from = "Map<String, Value>")]
pub(super) struct WithCommands {
    account: Account,
    commands: Commands,
}

impl TryFrom<Map<String, Value>> for WithCommands {
    type Error = String;

    fn try_from(mut said: Map<String, Value>) -> Result<Self, String> {
        let commands = said.remove("commands").map(|its| {
            let why = |why: String| format!("commands: {}", why.replacen("commands: ", "", 1));
            with_its_place(its).map_err(why)
        });
        Ok(Self {
            commands: commands.transpose()?.unwrap_or_default(),
            account: with_its_place(said.into())?,
        })
    }
}

impl WithCommands {
    pub(super) fn apart(self) -> (Account, Commands) {
        (self.account, self.commands)
    }
}

pub fn saved_with_a_sign_in<'de, D>(from: D) -> Result<Option<Account>, D::Error>
where
    D: Deserializer<'de>,
{
    let saved = Option::<Value>::deserialize(from)?.map(account_once_saved);
    let saved = saved.map(serde_json::from_value).transpose();
    saved.map_err(D::Error::custom)
}

impl Account {
    pub fn authorize(&self) -> &str {
        &self.authorize
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn client(&self) -> &str {
        &self.client
    }

    pub fn scopes(&self) -> impl Iterator<Item = &str> {
        self.scopes.iter().map(String::as_str)
    }

    pub fn who(&self) -> Option<&Who> {
        self.who.as_ref()
    }

    pub fn revoke(&self) -> Option<&str> {
        self.revoke.as_deref()
    }

    pub fn resource(&self) -> Option<&str> {
        self.resource.as_deref()
    }

    pub fn resource_host(&self) -> Option<&str> {
        self.resource()?.strip_prefix("https://")
    }

    pub(super) fn names_a_resource(&self) -> bool {
        self.resource.is_some() || self.revoke.is_some()
    }

    pub(super) fn hosts_of_its_service(&self) -> impl Iterator<Item = &str> {
        let signs_in_at = self.resource.is_none().then(|| self.signs_in_at());
        self.hosts().chain(signs_in_at)
    }

    pub(super) fn is_of_an_older_api(&self) -> bool {
        self.who.is_none() && !self.hosts.values().any(|word| name_in(word).is_some())
    }

    pub fn signs_in_at(&self) -> &str {
        host_of(&self.authorize).unwrap_or_default()
    }

    pub fn site(&self) -> String {
        format!("https://{}", self.signs_in_at())
    }

    pub fn also_used_at(&self) -> impl Iterator<Item = &str> {
        let first = self.signs_in_at();
        self.hosts().filter(move |host| *host != first)
    }

    pub fn hosts(&self) -> impl Iterator<Item = &str> {
        self.hosts.keys().map(String::as_str)
    }

    pub fn word_for(&self, host: &str) -> Option<&str> {
        self.hosts.get(host).map(String::as_str)
    }

    pub fn may_go_to(
        &self,
        (host, is_usual): (&str, bool),
        server: Option<&Service>,
    ) -> Result<&str, String> {
        if server.is_some_and(|its| its.host() == host) {
            return Err(format!("{host} is only for its server's tools"));
        }
        let word = self.word_for(host).filter(|_| is_usual);
        word.ok_or_else(|| format!("{host} isn't one of the hosts its account is for"))
    }

    pub fn has_or_is_above(&self, host: &str) -> bool {
        self.hosts().any(|above| is_within(host, above))
    }

    pub fn can_sign_in(&self) -> bool {
        !self.client.is_empty()
    }

    pub fn is_what_was_signed_in_to(&self, then: &Self) -> bool {
        self.client == then.client && self.is_that_of_another_build(then)
    }

    pub fn is_that_of_another_build(&self, then: &Self) -> bool {
        let what = |its: &Self| {
            let Self {
                authorize,
                token,
                scopes,
                resource,
                hosts,
                ..
            } = its.clone();
            (authorize, token, scopes, resource, hosts)
        };
        what(self) == what(then)
    }

    pub fn is_within(&self, had: &Self) -> bool {
        let is_had = |(host, word): (&String, &String)| had.hosts.get(host) == Some(word);
        let who_ok = self.who.is_none() || self.who == had.who;
        (&self.authorize, &self.token, &self.client) == (&had.authorize, &had.token, &had.client)
            && self.resource == had.resource
            && who_ok
            && self.scopes.is_subset(&had.scopes)
            && self.hosts.iter().all(is_had)
    }
}

pub(super) fn is_plain(text: &str) -> bool {
    let is_fine = |c: char| c.is_ascii_graphic() && !matches!(c, '"' | '\\');
    text.len() <= LONGEST && text.chars().all(is_fine)
}

fn is_word(word: &str) -> bool {
    let is_fine = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let has_a_name_too = word.eq_ignore_ascii_case(BASIC.trim_end());
    (1..=LONGEST_WORD).contains(&word.len()) && word.chars().all(is_fine) && !has_a_name_too
}

pub fn name_in(word: &str) -> Option<&str> {
    word.strip_prefix(BASIC).filter(|name| is_word(name))
}

pub(super) fn host_of(url: &str) -> Result<&str, String> {
    let refused = || "needs a whole address without a ?, such as https://acme.dev/mcp".to_owned();
    let rest = url.strip_prefix("https://").ok_or_else(refused)?;
    let host = rest.split('/').next().unwrap_or(rest);
    let is_an_address = is_plain(url) && !url.contains(['?', '#']) && is_public_host(host);
    is_an_address.then_some(host).ok_or_else(refused)
}

pub fn is_within(host: &str, site: &str) -> bool {
    let below = host.strip_suffix(site);
    below.is_some_and(|below| below.is_empty() || below.ends_with('.'))
}

pub(super) fn is_public_host(host: &str) -> bool {
    let labels: Vec<_> = host.split('.').collect();
    let is_label = |label: &&str| {
        let is_fine = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        let is_inside = !label.starts_with('-') && !label.ends_with('-');
        (1..=LONGEST_LABEL).contains(&label.len()) && is_inside && label.chars().all(is_fine)
    };
    let last = labels.last().copied().unwrap_or_default();
    host.len() <= LONGEST_HOST
        && labels.len() > 1
        && labels.iter().all(is_label)
        && last.starts_with(|c: char| c.is_ascii_lowercase())
        && !NEVER_PUBLIC.contains(&last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn said() -> Value {
        json!({
            "authorize": "https://acme.dev/oauth/authorize/",
            "token": "https://acme.dev/oauth/token/",
            "client": "abc",
            "scopes": ["org:read", "event:write"],
            "hosts": {"acme.dev": "Bearer", "mcp.acme.dev": "Acme-Bearer"},
        })
    }

    fn with(field: &str, value: Value) -> Result<Account, String> {
        let mut said = said();
        said[field] = value;
        serde_json::from_value(said).map_err(|error| error.to_string())
    }

    #[test]
    fn it_says_where_you_sign_in_and_who_gets_it() {
        let it: Account = serde_json::from_value(said()).unwrap();
        assert_eq!(it.signs_in_at(), "acme.dev");
        assert_eq!(it.also_used_at().collect::<Vec<_>>(), ["mcp.acme.dev"]);
        assert_eq!(it.word_for("mcp.acme.dev"), Some("Acme-Bearer"));
        assert_eq!(it.word_for("evilacme.dev"), None);
        let again = serde_json::to_value(&it).unwrap();
        assert_eq!(serde_json::from_value::<Account>(again).unwrap(), it);
    }

    #[test]
    fn it_says_who_you_are_where_its_token_may_go() {
        let who = |url: &str, at: &str| with("who", json!({"url": url, "pointer": at}));
        let it = who("https://acme.dev/user", "/user/login").unwrap();
        let who_is = |answer: &Value| it.who().unwrap().is_in(answer).map(str::to_owned);
        let dana = json!({"user": {"login": "dana"}});
        assert_eq!(who_is(&dana).as_deref(), Some("dana"));
        for answer in [json!({}), json!({"user": {"login": 7}}), json!("dana")] {
            assert_eq!(who_is(&answer), None);
        }
        for (url, at, why) in [
            ("https://evil.dev/user", "/login", "one of its hosts"),
            ("http://acme.dev/user", "/login", "whole address"),
            ("https://acme.dev/user", "login", "a place in the answer"),
        ] {
            let refused = who(url, at).unwrap_err();
            assert!(refused.contains(why), "{url} {at}: {refused}");
        }
    }

    #[test]
    fn a_resource_is_the_one_host_that_its_tokens_are_for() {
        let resource = |url: &str, hosts: Value| {
            let mut said = said();
            said["resource"] = json!(url);
            said["hosts"] = hosts;
            serde_json::from_value::<Account>(said).map_err(|error| error.to_string())
        };
        let its = || json!({"files.dev": "Bearer"});
        let it = resource("https://files.dev", its()).unwrap();
        assert_eq!(it.resource(), Some("https://files.dev"));
        assert_eq!(it.resource_host(), Some("files.dev"));
        assert_eq!(it.hosts_of_its_service().collect::<Vec<_>>(), ["files.dev"]);
        let again = serde_json::to_value(&it).unwrap();
        assert_eq!(serde_json::from_value::<Account>(again).unwrap(), it);
        for (url, hosts, why) in [
            ("https://files.dev/", its(), "only https:// and a host"),
            ("https://files.dev/api", its(), "only https:// and a host"),
            ("http://files.dev", its(), "whole address"),
            ("https://other.dev", its(), "only its host"),
            (
                "https://files.dev",
                json!({"files.dev": "Bearer", "acme.dev": "Bearer"}),
                "only its host",
            ),
        ] {
            let refused = resource(url, hosts).unwrap_err();
            assert!(refused.contains(why), "{url}: {refused}");
        }
        let before = with("hosts", its()).unwrap();
        assert!(!it.is_what_was_signed_in_to(&before));
        assert!(!it.is_within(&before) && !before.is_within(&it));
    }

    #[test]
    fn a_sign_in_is_revoked_where_it_was_made() {
        let it = with("revoke", json!("https://acme.dev/oauth/revoke")).unwrap();
        assert_eq!(it.revoke(), Some("https://acme.dev/oauth/revoke"));
        let refused = with("revoke", json!("https://evil.dev/revoke")).unwrap_err();
        assert!(refused.contains("same host"), "{refused}");
        let before: Account = serde_json::from_value(said()).unwrap();
        assert!(it.is_what_was_signed_in_to(&before) && it.is_within(&before));
    }

    #[test]
    fn a_token_can_be_the_password_of_a_name() {
        let it = with("hosts", json!({"acme.dev": "Basic x-access-token"})).unwrap();
        assert_eq!(it.word_for("acme.dev"), Some("Basic x-access-token"));
        assert_eq!(name_in("Basic x-access-token"), Some("x-access-token"));
        for word in ["Basic", "Bearer x", "Basic ", "Basic a b", "Basic a:b"] {
            assert_eq!(name_in(word), None, "{word}");
        }
        assert!(!it.is_of_an_older_api());
        let who = json!({"url": "https://acme.dev/user", "pointer": "/login"});
        assert!(!with("who", who).unwrap().is_of_an_older_api());
        assert!(with("client", json!("")).unwrap().is_of_an_older_api());
    }

    #[test]
    fn a_sign_in_never_goes_where_nobody_can_see_that_it_would() {
        for (field, value, why) in [
            ("token", json!("https://evil.dev/token"), "same host"),
            ("token", json!("http://acme.dev/token"), "whole address"),
            (
                "token",
                json!("https://acme.dev:8443/token"),
                "whole address",
            ),
            (
                "token",
                json!("https://acme.dev@evil.dev/"),
                "whole address",
            ),
            (
                "token",
                json!("https://acme.dev\\.evil.dev/"),
                "whole address",
            ),
            (
                "authorize",
                json!("https://acme.dev/authorize?client_id=other"),
                "without a ?",
            ),
            (
                "token",
                json!("https://acme.dev/token?for=other"),
                "without a ?",
            ),
            ("client", json!("a b"), "can't be sent"),
            ("secret", json!("hush"), "unknown field `secret`"),
            ("scopes", json!(["org:read admin"]), "spaces"),
            ("hosts", json!({}), "1 to 16"),
            ("hosts", json!({"*.acme.dev": "Bearer"}), "public name"),
            ("hosts", json!({"localhost": "Bearer"}), "public name"),
            ("hosts", json!({"nas.local": "Bearer"}), "public name"),
            ("hosts", json!({"10.0.0.5": "Bearer"}), "public name"),
            ("hosts", json!({"127.0.0.0x1": "Bearer"}), "public name"),
            ("hosts", json!({"acme.dev:443": "Bearer"}), "public name"),
            ("hosts", json!({"Acme.dev": "Bearer"}), "public name"),
            ("hosts", json!({"acme.dev": "Bearer x"}), "before a token"),
            ("hosts", json!({"acme.dev": ""}), "before a token"),
            ("hosts", json!({"acme.dev": "Basic"}), "before a token"),
            ("hosts", json!({"acme.dev": "basic"}), "before a token"),
        ] {
            let refused = with(field, value.clone()).unwrap_err();
            assert!(refused.contains(why), "{field} {value}: {refused}");
        }
    }

    #[test]
    fn a_sign_in_is_over_once_the_file_says_another() {
        let then: Account = serde_json::from_value(said()).unwrap();
        assert!(then.is_what_was_signed_in_to(&then));
        for (field, value) in [
            ("authorize", json!("https://acme.dev/authorize")),
            ("token", json!("https://acme.dev/token")),
            ("client", json!("another")),
            ("scopes", json!(["org:read"])),
            ("hosts", json!({"acme.dev": "Bearer"})),
            (
                "hosts",
                json!({"acme.dev": "Bearer", "mcp.acme.dev": "Bearer"}),
            ),
        ] {
            let now = with(field, value).unwrap();
            assert!(!now.is_what_was_signed_in_to(&then), "{field}");
        }
        let cannot_sign_in = with("client", json!("")).unwrap();
        assert!(!cannot_sign_in.can_sign_in());
        assert!(cannot_sign_in.is_that_of_another_build(&then));
        assert!(then.is_that_of_another_build(&cannot_sign_in));
        let elsewhere = with("token", json!("https://acme.dev/token")).unwrap();
        assert!(!elsewhere.is_that_of_another_build(&then));
    }

    #[test]
    fn whats_below_one_of_its_hosts_starts_at_a_dot() {
        let it = with("hosts", json!({"us.acme.dev": "Bearer"})).unwrap();
        for host in ["us.acme.dev", "o1.ingest.us.acme.dev"] {
            assert!(it.has_or_is_above(host), "{host}");
        }
        for host in ["acme.dev", "evilus.acme.dev", "us.acme.dev.evil.dev", ""] {
            assert!(!it.has_or_is_above(host), "{host}");
        }
    }

    #[test]
    fn an_update_that_reaches_further_wants_more() {
        let had: Account = serde_json::from_value(said()).unwrap();
        let less = with("scopes", json!(["org:read"])).unwrap();
        assert!(less.is_within(&had) && !had.is_within(&less));
        for (field, value) in [
            ("authorize", json!("https://acme.dev/authorize")),
            ("token", json!("https://acme.dev/token")),
            ("client", json!("another")),
            (
                "hosts",
                json!({"acme.dev": "Bearer", "mcp.acme.dev": "Bearer"}),
            ),
            (
                "hosts",
                json!({"acme.dev": "Bearer", "mcp.acme.dev": "Acme-Bearer", "b.dev": "Bearer"}),
            ),
        ] {
            assert!(!with(field, value).unwrap().is_within(&had), "{field}");
        }
    }
}
