use meh_link::shared::McpServer;
use std::collections::BTreeMap;
use url::{Host, Url};

const DRAWN_BY_US: &str = "github.com";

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

pub fn popular_sites() -> impl Iterator<Item = &'static str> {
    let all = ALL.iter().map(|it| it.site);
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
            let mut all = ALL.iter();
            let known = all.find(|it| it.servers().iter().any(is_it))?;
            Some(known.site.to_owned())
        }
        McpServer::Http { url, .. } => {
            let url = Url::parse(url).ok().filter(|url| url.scheme() == "https")?;
            let known = host_of(url.as_str()).and_then(at);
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
mod tests;
