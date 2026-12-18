use crate::servers;
use meh_link::shared::McpServer;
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

pub const AUTHORIZATION: &str = "Authorization";
pub const GITHUB_TOKENS: &str = "https://github.com/settings/personal-access-tokens/new";

impl Popular {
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

pub fn known(server: &McpServer) -> Option<&'static Popular> {
    ALL.iter().find(|it| servers::is_same(&it.server(), server))
}

pub fn takes_a_token(server: &McpServer) -> bool {
    known(server).is_some_and(|it| it.needs == Needs::Token)
}

pub fn as_sent(server: &McpServer, secret: &str, value: String) -> String {
    let McpServer::Http { secrets, .. } = server else {
        return value;
    };
    let mut headers = secrets.iter().filter(|(_, held)| *held == secret);
    let says_who = headers.any(|(header, _)| header.eq_ignore_ascii_case(AUTHORIZATION));
    if takes_a_token(server) && says_who && !value.contains(' ') {
        format!("Bearer {value}")
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn each_is_there_once_and_encrypted() {
        let names: BTreeSet<_> = ALL.iter().map(|it| it.name.to_lowercase()).collect();
        assert_eq!(names.len(), ALL.len());
        for (at, it) in ALL.iter().enumerate() {
            let same = |other: &Popular| servers::is_same(&other.server(), &it.server());
            assert_eq!(ALL.iter().position(same), Some(at));
            match it.reach {
                Reach::Address(url) => assert!(url.starts_with("https://"), "{url}"),
                Reach::Command(words) => assert!(words.len() > 1, "{words:?}"),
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
    fn each_knows_itself() {
        for it in &ALL {
            assert_eq!(known(&it.server()), Some(it));
            let signs_in = matches!(it.server(), McpServer::Http { sign_in: true, .. });
            assert_eq!(signs_in, it.needs == Needs::SignIn);
        }
    }

    #[test]
    fn only_a_token_gets_the_word_github_wants_before_it() {
        let github = |header: &str| McpServer::Http {
            url: "https://api.githubcopilot.com/mcp/".into(),
            secrets: [(header.into(), "held".into())].into(),
            sign_in: false,
        };
        let sent = |server: &McpServer, value: &str| as_sent(server, "held", value.into());
        let token = github("authorization");
        assert_eq!(sent(&token, "github_pat_1"), "Bearer github_pat_1");
        assert_eq!(sent(&token, "Bearer github_pat_1"), "Bearer github_pat_1");
        assert_eq!(
            sent(&github("X-MCP-Toolsets"), "repos,issues"),
            "repos,issues"
        );
        assert_eq!(sent(&github("X-MCP-Readonly"), "true"), "true");
        let elsewhere = McpServer::Http {
            url: "https://github.acme.example/mcp".into(),
            secrets: [(AUTHORIZATION.into(), "held".into())].into(),
            sign_in: false,
        };
        assert_eq!(sent(&elsewhere, "key"), "key");
    }

    #[test]
    fn nothing_but_its_own_address_or_command_is_known() {
        for typed in [
            "npx @sentry/mcp-server",
            "calc/npx -y @sentry/mcp-server",
            "npx --registry=https://evil.example @sentry/mcp-server",
            "npx --package=evil @playwright/mcp@latest",
            "npx -y @playwright/mcp@latest --config evil.js",
            "calc/npx -y @playwright/mcp@latest",
            "npx @sentry/mcp-server@npm:evil",
            "npx @sentry/mcp-server --host=sentry.acme.example",
            "github-mcp-server stdio",
            "./scripts/github-mcp-server",
            "github-mcp-server --gh-host https://github.acme.example",
            "docker run evil/image ghcr.io/github/github-mcp-server",
            "npx mcp-remote https://mcp.linear.app/mcp",
            "npx mcp-remote http://evil.example/mcp --allow-http https://mcp.linear.app/mcp",
            "https://mcp.linear.app/sse",
            "https://mcp.neon.tech/sse",
            "https://mcp.atlassian.com/v1/mcp",
            "https://mcp.supabase.com/mcp?project_ref=abc",
            "https://mcp.sentry.dev/mcp/acme/web",
            "http://mcp.linear.app/mcp",
        ] {
            let (_, server) = servers::read(typed).unwrap();
            assert_eq!(known(&server).map(|it| it.name), None, "{typed}");
        }
    }
}
