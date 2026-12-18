use crate::shared::{McpServer, host_of};
use meh_proto::extension;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Address(&'static str),
    Sites(&'static [Site]),
    Command(&'static [&'static str]),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Site {
    pub name: &'static str,
    pub of: &'static str,
    pub url: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    SignIn,
    Token,
    Node,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Popular {
    pub name: &'static str,
    pub about: &'static str,
    pub reach: Reach,
    pub needs: Needs,
}

pub const ALL: [Popular; 13] = [
    Popular {
        name: "Sentry",
        about: "Errors, traces and logs",
        reach: Reach::Address("https://mcp.sentry.dev/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Linear",
        about: "Issues and projects",
        reach: Reach::Address("https://mcp.linear.app/mcp"),
        needs: Needs::SignIn,
    },
    GITHUB,
    Popular {
        name: "Context7",
        about: "Up-to-date docs for libraries",
        reach: Reach::Address("https://mcp.context7.com/mcp"),
        needs: Needs::Nothing,
    },
    Popular {
        name: "Notion",
        about: "Pages and databases",
        reach: Reach::Address("https://mcp.notion.com/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Atlassian",
        about: "Jira and Confluence",
        reach: Reach::Address("https://mcp.atlassian.com/v2/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Playwright",
        about: "Clicks through a browser. Needs Node",
        reach: Reach::Command(&["npx", "-y", "@playwright/mcp@latest"]),
        needs: Needs::Node,
    },
    Popular {
        name: "Datadog",
        about: "Logs, metrics and traces",
        reach: Reach::Sites(DATADOG),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Supabase",
        about: "Postgres, sign-ins and storage",
        reach: Reach::Address("https://mcp.supabase.com/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Cloudflare",
        about: "Workers, DNS and storage",
        reach: Reach::Address("https://mcp.cloudflare.com/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Neon",
        about: "Postgres databases",
        reach: Reach::Address("https://mcp.neon.tech/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "PlanetScale",
        about: "MySQL and Postgres databases",
        reach: Reach::Address("https://mcp.pscale.dev/mcp/planetscale"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "DeepWiki",
        about: "Answers about public repositories",
        reach: Reach::Address("https://mcp.deepwiki.com/mcp"),
        needs: Needs::Nothing,
    },
];

const DATADOG: &[Site] = &[
    Site {
        name: "US1",
        of: "datadoghq.com",
        url: "https://mcp.datadoghq.com/v1/mcp",
    },
    Site {
        name: "US3",
        of: "us3.datadoghq.com",
        url: "https://mcp.us3.datadoghq.com/v1/mcp",
    },
    Site {
        name: "US5",
        of: "us5.datadoghq.com",
        url: "https://mcp.us5.datadoghq.com/v1/mcp",
    },
    Site {
        name: "EU1",
        of: "datadoghq.eu",
        url: "https://mcp.datadoghq.eu/v1/mcp",
    },
    Site {
        name: "AP1",
        of: "ap1.datadoghq.com",
        url: "https://mcp.ap1.datadoghq.com/v1/mcp",
    },
    Site {
        name: "AP2",
        of: "ap2.datadoghq.com",
        url: "https://mcp.ap2.datadoghq.com/v1/mcp",
    },
    Site {
        name: "UK1",
        of: "uk1.datadoghq.com",
        url: "https://mcp.uk1.datadoghq.com/v1/mcp",
    },
];

const GITHUB_ADDRESS: &str = "https://api.githubcopilot.com/mcp/";

pub const GITHUB: Popular = Popular {
    name: "GitHub",
    about: "Pull requests, issues and code",
    reach: Reach::Address(GITHUB_ADDRESS),
    needs: Needs::Token,
};

pub const GITHUB_TOKENS: &str = "https://github.com/settings/personal-access-tokens/new";

impl Popular {
    pub fn sites(&self) -> &'static [Site] {
        match self.reach {
            Reach::Sites(sites) => sites,
            _ => &[],
        }
    }

    fn addresses(&self) -> Vec<&'static str> {
        match self.reach {
            Reach::Address(url) => vec![url],
            Reach::Sites(sites) => sites.iter().map(|site| site.url).collect(),
            Reach::Command(_) => vec![],
        }
    }

    pub fn hosts(&self) -> Vec<&'static str> {
        let addresses = self.addresses().into_iter();
        addresses.filter_map(host_of).collect()
    }

    pub fn server_at(&self, url: &str) -> McpServer {
        McpServer::Http {
            url: url.into(),
            secrets: BTreeMap::new(),
            sign_in: self.needs == Needs::SignIn,
        }
    }

    pub fn servers(&self) -> Vec<McpServer> {
        match self.reach {
            Reach::Command(words) => vec![McpServer::Command {
                command: words[0].into(),
                args: words[1..].iter().map(ToString::to_string).collect(),
                secrets: vec![],
            }],
            _ => {
                let addresses = self.addresses().into_iter();
                addresses.map(|url| self.server_at(url)).collect()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub is: &'static Popular,
    url: &'static str,
}

impl Place {
    pub fn server(&self) -> McpServer {
        self.is.server_at(self.url)
    }
}

pub fn at(host: &str) -> Option<Place> {
    ALL.iter().find_map(|is| {
        let mut addresses = is.addresses().into_iter();
        let url = addresses.find(|url| host_of(url) == Some(host))?;
        Some(Place { is, url })
    })
}

pub fn github() -> McpServer {
    GITHUB.server_at(GITHUB_ADDRESS)
}

pub fn service_name(host: &str) -> &str {
    match host {
        extension::GITHUB => GITHUB.name,
        host => at(host).map_or(host, |it| it.is.name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn each_is_there_once_and_encrypted() {
        let once = |all: Vec<String>| all.iter().collect::<BTreeSet<_>>().len() == all.len();
        assert!(once(ALL.iter().map(|it| it.name.to_lowercase()).collect()));
        let hosts = ALL.iter().flat_map(Popular::hosts);
        assert!(once(hosts.map(str::to_owned).collect()));
        for it in &ALL {
            for url in it.addresses() {
                assert!(url.starts_with("https://"), "{url}");
            }
            assert_eq!(it.addresses().len(), it.hosts().len());
            assert!(!it.servers().is_empty());
            for server in it.servers() {
                let signs_in = matches!(server, McpServer::Http { sign_in: true, .. });
                assert_eq!(signs_in, it.needs == Needs::SignIn);
            }
        }
    }

    #[test]
    fn each_says_what_it_is_for_in_a_few_words() {
        for it in &ALL {
            assert!(it.about.len() <= 40, "{}", it.about);
            assert!(!it.about.ends_with('.') && !it.about.contains("http"));
            let is_a_command = matches!(it.reach, Reach::Command(_));
            assert_eq!(it.needs == Needs::Node, is_a_command);
            assert_eq!(is_a_command, it.about.contains("Needs Node"));
        }
    }

    #[test]
    fn a_host_leads_to_the_one_there_and_a_command_has_none() {
        for it in &ALL {
            assert_eq!(
                it.hosts().is_empty(),
                it.needs == Needs::Node,
                "{}",
                it.name
            );
            for (host, server) in it.hosts().into_iter().zip(it.servers()) {
                let place = at(host).unwrap();
                assert_eq!((place.is, place.server()), (it, server));
            }
        }
        assert_eq!(at("mcp.notion.com").unwrap().is.name, "Notion");
        for host in [
            "",
            "npx",
            "Playwright",
            "notion.com",
            "mcp.notion.com.evil.example",
        ] {
            assert_eq!(at(host), None, "{host}");
        }
    }

    #[test]
    fn each_site_of_datadog_is_datadog() {
        let sites = at("mcp.datadoghq.com").unwrap().is.sites();
        let names: Vec<_> = sites.iter().map(|site| site.name).collect();
        assert_eq!(names, ["US1", "US3", "US5", "EU1", "AP1", "AP2", "UK1"]);
        for site in sites {
            assert_eq!(site.url, format!("https://mcp.{}/v1/mcp", site.of));
            let place = at(&format!("mcp.{}", site.of)).unwrap();
            assert_eq!(place.is.name, "Datadog");
            assert_eq!(place.server(), place.is.server_at(site.url));
        }
        assert_eq!(at("mcp.us2.ddog-gov.com"), None);
        assert!(at("mcp.sentry.dev").unwrap().is.sites().is_empty());
    }

    #[test]
    fn what_extensions_ask_github_is_not_the_server_for_agents() {
        assert_eq!(at(extension::GITHUB), None);
        assert_eq!(service_name(extension::GITHUB), "GitHub");
        assert_eq!(service_name("mcp.sentry.dev"), "Sentry");
        assert_eq!(service_name("mcp.acme.dev"), "mcp.acme.dev");
    }
}
