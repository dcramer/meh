use super::{
    Account,
    account::{MOST_HOSTS, is_public_host},
};
use std::{collections::BTreeMap, fmt::Write as _};

pub const FILE: &str = "gitconfig";
pub const VARIABLES: &str = "GIT_CONFIG_";
const ALL_BELOW: &str = "*.";

fn is_below(host: &str) -> bool {
    host.starts_with(ALL_BELOW)
}

pub fn are_hosts(hosts: &[String]) -> bool {
    let is_one = |host: &String| is_public_host(host.strip_prefix(ALL_BELOW).unwrap_or(host));
    hosts.len() <= MOST_HOSTS
        && hosts.iter().all(is_one)
        && !hosts.iter().all(|host| is_below(host))
}

pub fn are_of(hosts: &[String], account: &Account) -> bool {
    let mut proxied_hosts = hosts.iter().filter(|host| !is_below(host));
    proxied_hosts.all(|host| account.word_for(host).is_some())
}

fn sends_no_sign_in(config: &mut String, url: &str) {
    let _ = write!(
        config,
        "[http \"{url}/\"]\n\textraHeader = Authorization:\n"
    );
}

pub fn file(hosts: &[String]) -> String {
    let mut config = String::new();
    for host in hosts {
        if is_below(host) {
            sends_no_sign_in(&mut config, &format!("https://{host}"));
            continue;
        }
        let _ = writeln!(config, "[url \"http://{host}/\"]");
        for how in ["insteadOf", "pushInsteadOf"] {
            for written in [
                format!("https://{host}/"),
                format!("git@{host}:"),
                format!("ssh://git@{host}/"),
            ] {
                let _ = writeln!(config, "\t{how} = {written}");
            }
        }
        for url in ["http://", "https://", "https://*."] {
            sends_no_sign_in(&mut config, &format!("{url}{host}"));
        }
    }
    config.push_str("[include]\n\tpath = /etc/gitconfig\n");
    config
}

pub fn env(hosts: &[String], proxy_url: &str, files: &str) -> BTreeMap<String, String> {
    let mut settings = vec![(format!("credential.{proxy_url}.helper"), String::new())];
    for host in hosts.iter().filter(|host| !is_below(host)) {
        let at = format!("http.http://{host}/");
        settings.push((format!("{at}.proxy"), proxy_url.to_owned()));
        settings.push((format!("{at}.proxyAuthMethod"), "basic".to_owned()));
    }
    let named = |what: &str| format!("{VARIABLES}{what}");
    let mut env = BTreeMap::from([
        (named("SYSTEM"), format!("{files}/{FILE}")),
        (named("NOSYSTEM"), "0".to_owned()),
        (named("COUNT"), settings.len().to_string()),
    ]);
    for (at, (key, value)) in settings.into_iter().enumerate() {
        env.insert(named(&format!("KEY_{at}")), key);
        env.insert(named(&format!("VALUE_{at}")), value);
    }
    env
}
