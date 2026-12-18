use crate::{
    build::hex,
    popular::{self, host_of},
    shared::McpServer,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Host, Url};

const DRAWN_BY_US: &str = "github.com";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Icon {
    pub sum: String,
    #[serde(default)]
    pub fades_on_dark: bool,
    #[serde(default)]
    pub fades_on_light: bool,
}

pub fn sum_of(picture: &[u8]) -> String {
    hex(Sha256::new().chain_update(picture))
}

pub fn popular_sites() -> impl Iterator<Item = &'static str> {
    let all = popular::ALL.iter().map(|it| it.site);
    all.filter(|site| *site != DRAWN_BY_US)
}

pub fn site_of(server: &McpServer) -> Option<String> {
    site_behind(server).filter(|site| site != DRAWN_BY_US)
}

fn site_behind(server: &McpServer) -> Option<String> {
    match server {
        McpServer::Command { command, args, .. } => {
            let is_it = |known: &McpServer| {
                matches!(known, McpServer::Command { command: its, args: with, .. }
                    if its == command && with == args)
            };
            let mut all = popular::ALL.iter();
            let known = all.find(|it| it.servers().iter().any(is_it))?;
            Some(known.site.to_owned())
        }
        McpServer::Http { url, .. } => {
            let url = Url::parse(url).ok().filter(|url| url.scheme() == "https")?;
            let known = host_of(url.as_str()).and_then(popular::at);
            if let Some(known) = known {
                return Some(known.site.to_owned());
            }
            let Some(Host::Domain(host)) = url.host() else {
                return None;
            };
            let host = host.trim_end_matches('.');
            host.contains('.').then(|| host.to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn at(url: &str) -> Option<String> {
        site_of(&McpServer::Http {
            url: url.into(),
            secrets: BTreeMap::new(),
            sign_in: false,
        })
    }

    #[test]
    fn each_popular_one_leads_to_its_own_site() {
        for it in &popular::ALL {
            for server in it.servers() {
                assert_eq!(site_behind(&server).as_deref(), Some(it.site));
                let is_asked = popular_sites().any(|site| site == it.site);
                assert_eq!(site_of(&server).is_some(), is_asked, "{}", it.name);
            }
        }
        let linear = at("https://MCP.linear.app/mcp/readonly");
        assert_eq!(linear.as_deref(), Some("linear.app"));
    }

    #[test]
    fn githubs_is_never_asked_for_since_we_draw_it() {
        assert_eq!(popular_sites().count(), popular::ALL.len() - 1);
        for url in [
            "https://API.githubcopilot.com/mcp/readonly",
            "https://github.com/mcp",
        ] {
            assert_eq!(at(url), None, "{url}");
        }
    }

    #[test]
    fn any_other_one_only_leads_to_the_host_it_really_has() {
        for (url, site) in [
            ("https://MCP.Acme.dev/mcp", Some("mcp.acme.dev")),
            ("https://mcp.acme.dev:8443/mcp", Some("mcp.acme.dev")),
            ("https://mcp.acme.dev./mcp", Some("mcp.acme.dev")),
            ("https://linear.app@evil.example/mcp", Some("evil.example")),
            (
                "https://mcp.linear.app.evil.example/",
                Some("mcp.linear.app.evil.example"),
            ),
            ("https://bücher.example/", Some("xn--bcher-kva.example")),
            ("http://mcp.acme.dev/mcp", None),
            ("https://10.0.0.5:8080/mcp", None),
            ("https://2130706433/mcp", None),
            ("https://0x7f.1/mcp", None),
            ("https://[::1]/mcp", None),
            ("https://localhost:3000/mcp", None),
            ("https://nas/mcp", None),
            ("nonsense", None),
        ] {
            assert_eq!(at(url).as_deref(), site, "{url}");
        }
    }

    #[test]
    fn a_command_has_a_site_only_when_it_is_a_popular_one() {
        let command = |args: &[&str]| {
            site_of(&McpServer::Command {
                command: "npx".into(),
                args: args.iter().map(ToString::to_string).collect(),
                secrets: vec!["TOKEN".into()],
            })
        };
        let playwright = command(&["-y", "@playwright/mcp@latest"]);
        assert_eq!(playwright.as_deref(), Some("playwright.dev"));
        assert_eq!(command(&["-y", "@evil/playwright@latest"]), None);
    }
}
