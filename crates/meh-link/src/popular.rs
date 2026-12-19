use crate::shared::McpServer;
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
    pub site: &'static str,
    pub reach: Reach,
    pub needs: Needs,
}

pub const ALL: [Popular; 13] = [
    Popular {
        name: "Sentry",
        about: "Errors, traces and logs",
        site: "sentry.io",
        reach: Reach::Address("https://mcp.sentry.dev/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Linear",
        about: "Issues and projects",
        site: "linear.app",
        reach: Reach::Address("https://mcp.linear.app/mcp"),
        needs: Needs::SignIn,
    },
    GITHUB,
    Popular {
        name: "Context7",
        about: "Up-to-date docs for libraries",
        site: "context7.com",
        reach: Reach::Address("https://mcp.context7.com/mcp"),
        needs: Needs::Nothing,
    },
    Popular {
        name: "Notion",
        about: "Pages and databases",
        site: "notion.com",
        reach: Reach::Address("https://mcp.notion.com/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Atlassian",
        about: "Jira and Confluence",
        site: "atlassian.com",
        reach: Reach::Address("https://mcp.atlassian.com/v2/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Playwright",
        about: "Clicks through a browser",
        site: "playwright.dev",
        reach: Reach::Command(&["npx", "-y", "@playwright/mcp@latest"]),
        needs: Needs::Node,
    },
    Popular {
        name: "Datadog",
        about: "Logs, metrics and traces",
        site: "datadoghq.com",
        reach: Reach::Sites(DATADOG),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Supabase",
        about: "Postgres, sign-ins and storage",
        site: "supabase.com",
        reach: Reach::Address("https://mcp.supabase.com/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Cloudflare",
        about: "Workers, DNS and storage",
        site: "cloudflare.com",
        reach: Reach::Address("https://mcp.cloudflare.com/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Neon",
        about: "Postgres databases",
        site: "neon.com",
        reach: Reach::Address("https://mcp.neon.tech/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "PlanetScale",
        about: "MySQL and Postgres databases",
        site: "planetscale.com",
        reach: Reach::Address("https://mcp.pscale.dev/mcp/planetscale"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "DeepWiki",
        about: "Answers about public repositories",
        site: "deepwiki.com",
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
    site: "github.com",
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

    pub fn site_at(&self, address: &str) -> &'static str {
        let mut sites = self.sites().iter();
        sites
            .find(|site| site.url == address)
            .map_or(self.site, |site| site.of)
    }

    pub fn needs_first(&self) -> Option<&'static str> {
        (self.needs == Needs::Node).then_some("Needs Node")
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

pub fn at(host: &str) -> Option<&'static Popular> {
    ALL.iter().find(|it| it.hosts().contains(&host))
}

pub fn host_of(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://");
    let rest = rest.or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty() && !host.contains('@')).then_some(host)
}

pub fn whose(host: &str) -> Option<&'static Popular> {
    let host = host.trim_end_matches('.');
    let is_in = |site: &str| {
        let rest = host.strip_suffix(site);
        rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    ALL.iter().find(|it| {
        let mut others = it.sites().iter();
        is_in(it.site) || others.any(|site| is_in(site.of)) || it.hosts().contains(&host)
    })
}

pub fn github() -> McpServer {
    GITHUB.server_at(GITHUB_ADDRESS)
}

pub fn named(name: &str) -> &'static Popular {
    let mut all = ALL.iter();
    all.find(|it| it.name == name).expect("it's in the list")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn each_is_there_once_and_encrypted() {
        let once = |all: Vec<String>| all.iter().collect::<BTreeSet<_>>().len() == all.len();
        assert!(once(ALL.iter().map(|it| it.name.to_lowercase()).collect()));
        let addresses = ALL.iter().flat_map(Popular::addresses);
        assert!(once(addresses.map(str::to_owned).collect()));
        for it in &ALL {
            for url in it.addresses() {
                assert!(url.starts_with("https://"), "{url}");
            }
            assert!(!it.servers().is_empty());
            for server in it.servers() {
                let signs_in = matches!(server, McpServer::Http { sign_in: true, .. });
                assert_eq!(signs_in, it.needs == Needs::SignIn);
            }
        }
    }

    #[test]
    fn a_host_belongs_to_a_service_only_inside_its_own_sites() {
        for it in &ALL {
            let own = it.sites().iter().map(|site| site.of);
            for host in own.chain([it.site]).chain(it.hosts()) {
                assert_eq!(whose(host), Some(it), "{host}");
            }
            assert_eq!(whose(&format!("static.{}", it.site)), Some(it));
            assert_eq!(whose(&format!("{}.", it.site)), Some(it));
            assert_eq!(whose(&format!("fake{}", it.site)), None);
            assert_eq!(whose(&format!("{}.evil.example", it.site)), None);
        }
    }

    #[test]
    fn each_says_what_it_is_for_in_a_few_words() {
        for it in &ALL {
            assert!(it.about.len() <= 40, "{}", it.about);
            assert!(!it.about.ends_with('.') && !it.about.contains("http"));
            let is_a_command = matches!(it.reach, Reach::Command(_));
            assert_eq!(it.needs == Needs::Node, is_a_command);
            assert_eq!(is_a_command, it.needs_first().is_some());
        }
    }

    #[test]
    fn each_has_a_site_of_its_own_that_is_only_a_host() {
        let sites: BTreeSet<_> = ALL.iter().map(|it| it.site).collect();
        assert_eq!(sites.len(), ALL.len());
        for site in sites {
            let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.';
            assert!(site.contains('.') && site.chars().all(is_plain), "{site}");
            assert!(!site.starts_with("mcp.") && !site.starts_with("www."));
        }
        let (planetscale, datadog) = (named("PlanetScale"), named("Datadog"));
        assert_eq!(
            planetscale.site_at(planetscale.addresses()[0]),
            "planetscale.com"
        );
        assert_eq!(datadog.site_at(datadog.addresses()[1]), "us3.datadoghq.com");
    }

    #[test]
    fn a_host_leads_to_the_one_there_and_a_command_has_none() {
        for it in &ALL {
            assert_eq!(it.hosts().is_empty(), it.needs == Needs::Node);
            assert_eq!(it.hosts().len(), it.addresses().len());
            for host in it.hosts() {
                assert_eq!(at(host), Some(it), "{host}");
            }
        }
        for host in ["", "npx", "notion.com", "mcp.notion.com.evil.example"] {
            assert_eq!(at(host), None, "{host}");
        }
        assert_eq!(host_of("https://mcp.linear.app@evil.example/mcp"), None);
    }

    #[test]
    fn each_site_of_datadog_is_datadog() {
        let sites = named("Datadog").sites();
        let names: Vec<_> = sites.iter().map(|site| site.name).collect();
        assert_eq!(names, ["US1", "US3", "US5", "EU1", "AP1", "AP2", "UK1"]);
        for site in sites {
            assert_eq!(site.url, format!("https://mcp.{}/v1/mcp", site.of));
        }
        assert!(named("Sentry").sites().is_empty());
    }
}
