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
