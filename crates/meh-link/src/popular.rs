use crate::shared::{McpServer, host_of};
use meh_proto::extension;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Address(&'static str),
    Command(&'static [&'static str]),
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

pub const ALL: [Popular; 12] = [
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
        name: "PostHog",
        about: "Product analytics and flags",
        reach: Reach::Address("https://mcp.posthog.com/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "Neon",
        about: "Postgres databases",
        reach: Reach::Address("https://mcp.neon.tech/mcp"),
        needs: Needs::SignIn,
    },
    Popular {
        name: "DeepWiki",
        about: "Answers about public repositories",
        reach: Reach::Address("https://mcp.deepwiki.com/mcp"),
        needs: Needs::Nothing,
    },
];

pub const GITHUB: Popular = Popular {
    name: "GitHub",
    about: "Pull requests, issues and code",
    reach: Reach::Address("https://api.githubcopilot.com/mcp/"),
    needs: Needs::Token,
};

pub const GITHUB_TOKENS: &str = "https://github.com/settings/personal-access-tokens/new";

impl Popular {
    pub fn host(&self) -> Option<&'static str> {
        match self.reach {
            Reach::Address(url) => host_of(url),
            Reach::Command(_) => None,
        }
    }

    pub fn server(&self) -> McpServer {
        match self.reach {
            Reach::Address(url) => McpServer::Http {
                url: url.into(),
                secrets: BTreeMap::new(),
                sign_in: self.needs == Needs::SignIn,
            },
            Reach::Command(words) => McpServer::Command {
                command: words[0].into(),
                args: words[1..].iter().map(ToString::to_string).collect(),
                secrets: vec![],
            },
        }
    }
}

pub fn at(host: &str) -> Option<&'static Popular> {
    ALL.iter().find(|it| it.host() == Some(host))
}

pub fn service_name(host: &str) -> &str {
    match host {
        extension::GITHUB => GITHUB.name,
        host => at(host).map_or(host, |it| it.name),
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
        let hosts = ALL.iter().filter_map(Popular::host);
        assert!(once(hosts.map(str::to_owned).collect()));
        for it in &ALL {
            match it.reach {
                Reach::Address(url) => assert!(url.starts_with("https://"), "{url}"),
                Reach::Command(words) => assert!(words.len() > 1, "{words:?}"),
            }
            let signs_in = matches!(it.server(), McpServer::Http { sign_in: true, .. });
            assert_eq!(signs_in, it.needs == Needs::SignIn);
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
            assert_eq!(it.host(), it.server().host());
            assert_eq!(it.host().is_none(), it.needs == Needs::Node, "{}", it.name);
            assert_eq!(it.host().and_then(at), it.host().map(|_| it));
        }
        assert_eq!(at("mcp.notion.com").unwrap().name, "Notion");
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
    fn what_extensions_ask_github_is_not_the_server_for_agents() {
        assert_eq!(at(extension::GITHUB), None);
        assert_eq!(service_name(extension::GITHUB), "GitHub");
        assert_eq!(service_name("mcp.sentry.dev"), "Sentry");
        assert_eq!(service_name("mcp.acme.dev"), "mcp.acme.dev");
    }
}
