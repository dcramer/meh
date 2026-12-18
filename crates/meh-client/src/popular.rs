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
    programs: &'static [&'static str],
}

pub const ALL: [Popular; 12] = [
    Popular {
        name: "Sentry",
        about: "Errors, traces and logs",
        reach: Reach::Address("https://mcp.sentry.dev/mcp"),
        needs: Needs::SignIn,
        programs: &["@sentry/mcp-server"],
    },
    Popular {
        name: "Linear",
        about: "Issues and projects",
        reach: Reach::Address("https://mcp.linear.app/mcp"),
        needs: Needs::SignIn,
        programs: &[],
    },
    GITHUB,
    Popular {
        name: "Context7",
        about: "Up-to-date docs for libraries",
        reach: Reach::Address("https://mcp.context7.com/mcp"),
        needs: Needs::Nothing,
        programs: &["@upstash/context7-mcp"],
    },
    Popular {
        name: "Notion",
        about: "Pages and databases",
        reach: Reach::Address("https://mcp.notion.com/mcp"),
        needs: Needs::SignIn,
        programs: &["@notionhq/notion-mcp-server"],
    },
    Popular {
        name: "Atlassian",
        about: "Jira and Confluence",
        reach: Reach::Address("https://mcp.atlassian.com/v2/mcp"),
        needs: Needs::SignIn,
        programs: &[],
    },
    Popular {
        name: "Playwright",
        about: "Clicks through a browser. Needs Node",
        reach: Reach::Command(&["npx", "-y", "@playwright/mcp@latest"]),
        needs: Needs::Node,
        programs: &["@playwright/mcp"],
    },
    Popular {
        name: "Supabase",
        about: "Postgres, sign-ins and storage",
        reach: Reach::Address("https://mcp.supabase.com/mcp"),
        needs: Needs::SignIn,
        programs: &["@supabase/mcp-server-supabase"],
    },
    Popular {
        name: "Cloudflare",
        about: "Workers, DNS and storage",
        reach: Reach::Address("https://mcp.cloudflare.com/mcp"),
        needs: Needs::SignIn,
        programs: &["@cloudflare/mcp-server-cloudflare"],
    },
    Popular {
        name: "PostHog",
        about: "Product analytics and flags",
        reach: Reach::Address("https://mcp.posthog.com/mcp"),
        needs: Needs::SignIn,
        programs: &[],
    },
    Popular {
        name: "Neon",
        about: "Postgres databases",
        reach: Reach::Address("https://mcp.neon.tech/mcp"),
        needs: Needs::SignIn,
        programs: &["@neondatabase/mcp-server-neon"],
    },
    Popular {
        name: "DeepWiki",
        about: "Answers about public repositories",
        reach: Reach::Address("https://mcp.deepwiki.com/mcp"),
        needs: Needs::Nothing,
        programs: &[],
    },
];

pub const GITHUB: Popular = Popular {
    name: "GitHub",
    about: "Pull requests, issues and code",
    reach: Reach::Address("https://api.githubcopilot.com/mcp/"),
    needs: Needs::Token,
    programs: &[
        "ghcr.io/github/github-mcp-server",
        "github-mcp-server",
        "@modelcontextprotocol/server-github",
    ],
};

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

    fn is_at(&self, url: &str) -> bool {
        matches!(self.reach, Reach::Address(its) if place(its).0 == place(url).0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Known {
    pub is: &'static Popular,
    pub is_all_of_it: bool,
}

pub fn takes_a_token(server: &McpServer) -> bool {
    matches!(server, McpServer::Http { .. })
        && known(server).is_some_and(|known| known.is.needs == Needs::Token)
}

pub fn as_sent(server: &McpServer, key: String) -> String {
    if takes_a_token(server) && !key.contains(' ') {
        format!("Bearer {key}")
    } else {
        key
    }
}

pub fn known(server: &McpServer) -> Option<Known> {
    match server {
        McpServer::Http { url, .. } => at(url),
        McpServer::Command { command, args, .. } => {
            let words = [std::slice::from_ref(command), args].concat();
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let (program, rest) = started(&words)?;
            if program == "mcp-remote" {
                return at(rest.iter().find(|word| word.starts_with("https://"))?);
            }
            let is = ALL.iter().find(|it| it.programs.contains(&program))?;
            let is_all_of_it = !says_which_part(rest);
            Some(Known { is, is_all_of_it })
        }
    }
}

fn at(url: &str) -> Option<Known> {
    let is = ALL.iter().find(|it| it.is_at(url))?;
    let Reach::Address(its) = is.reach else {
        return None;
    };
    let path = place(url).1;
    let is_all_of_it =
        path == place(its).1 || ["", "mcp", "sse", "v1/mcp", "v1/sse"].contains(&path);
    Some(Known { is, is_all_of_it })
}

fn place(url: &str) -> (String, &str) {
    let rest = url.strip_prefix("https://").unwrap_or_default();
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    (host.to_lowercase(), path.trim_end_matches('/'))
}

fn started<'a>(words: &'a [&'a str]) -> Option<(&'a str, &'a [&'a str])> {
    let words = match words {
        [shell, "/c", rest @ ..] if file_name(shell) == "cmd" => rest,
        all => all,
    };
    let (first, rest) = words.split_first()?;
    let at = match (file_name(first), rest.first()) {
        ("npx" | "bunx", _) => rest.iter().position(|word| !word.starts_with('-'))?,
        ("pnpm" | "yarn", Some(&"dlx")) => {
            let mut after = rest[1..].iter();
            1 + after.position(|word| !word.starts_with('-'))?
        }
        ("docker" | "podman", _) => {
            let is_an_image = |word: &&str| word.starts_with("ghcr.io/");
            rest.iter().position(is_an_image)?
        }
        (program, _) => return Some((program, rest)),
    };
    Some((without_version(rest[at]), &rest[at + 1..]))
}

fn file_name(program: &str) -> &str {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let ends = [".exe", ".cmd"];
    ends.iter()
        .find_map(|end| name.strip_suffix(end))
        .unwrap_or(name)
}

fn without_version(package: &str) -> &str {
    let from = package.rfind('/').map_or(0, |slash| slash + 1);
    match package[from..].find(['@', ':']) {
        Some(at) => &package[..from + at],
        None => package,
    }
}

fn says_which_part(options: &[&str]) -> bool {
    let options = options.iter().filter(|word| word.starts_with("--"));
    options
        .flat_map(|option| option.split('=').next())
        .any(|option| ["project", "org"].iter().any(|part| option.contains(part)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn runs(command: &str) -> Option<(&'static str, bool)> {
        let (_, server) = crate::servers::read(command)?;
        known(&server).map(|it| (it.is.name, it.is_all_of_it))
    }

    #[test]
    fn each_is_there_once_and_encrypted() {
        let names: BTreeSet<_> = ALL.iter().map(|it| it.name.to_lowercase()).collect();
        assert_eq!(names.len(), ALL.len());
        let reaches: BTreeSet<_> = ALL.iter().map(|it| format!("{:?}", it.reach)).collect();
        assert_eq!(reaches.len(), ALL.len());
        let programs: Vec<_> = ALL.iter().flat_map(|it| it.programs).collect();
        assert_eq!(
            programs.iter().collect::<BTreeSet<_>>().len(),
            programs.len()
        );
        for it in &ALL {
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
            let found = known(&it.server()).unwrap();
            assert_eq!((found.is, found.is_all_of_it), (it, true));
            let signs_in = matches!(it.server(), McpServer::Http { sign_in: true, .. });
            assert_eq!(signs_in, it.needs == Needs::SignIn);
        }
    }

    #[test]
    fn a_token_is_sent_the_way_github_wants_it() {
        let sent = |server: &McpServer, key: &str| as_sent(server, key.into());
        let github = GITHUB.server();
        assert_eq!(sent(&github, "github_pat_1"), "Bearer github_pat_1");
        assert_eq!(sent(&github, "Bearer github_pat_1"), "Bearer github_pat_1");
        assert_eq!(sent(&ALL[1].server(), "lin_api_1"), "lin_api_1");
        let (_, local) = crate::servers::read("github-mcp-server stdio").unwrap();
        assert_eq!(sent(&local, "github_pat_1"), "github_pat_1");
    }

    #[test]
    fn the_same_one_is_known_however_it_was_set_up() {
        for (typed, name) in [
            ("https://mcp.linear.app/mcp/", "Linear"),
            ("https://MCP.linear.app/sse", "Linear"),
            ("https://mcp.atlassian.com/v1/mcp", "Atlassian"),
            ("npx -y mcp-remote https://mcp.linear.app/sse", "Linear"),
            (
                "npx -y @upstash/context7-mcp@latest --api-key abc",
                "Context7",
            ),
            ("cmd /c npx @sentry/mcp-server --access-token=abc", "Sentry"),
            (r"'C:\node\npx.cmd' @playwright/mcp@latest", "Playwright"),
            ("pnpm dlx @playwright/mcp", "Playwright"),
            (
                "docker run -i --rm -e TOKEN ghcr.io/github/github-mcp-server:v1",
                "GitHub",
            ),
            ("/usr/local/bin/github-mcp-server stdio", "GitHub"),
        ] {
            assert_eq!(runs(typed), Some((name, true)), "{typed}");
        }
    }

    #[test]
    fn one_project_of_it_is_not_all_of_it() {
        for typed in [
            "https://mcp.supabase.com/mcp?project_ref=abc",
            "npx @supabase/mcp-server-supabase --project-ref=abc",
        ] {
            assert_eq!(runs(typed), Some(("Supabase", false)), "{typed}");
        }
        let one = runs("https://mcp.sentry.dev/mcp/acme/web");
        assert_eq!(one, Some(("Sentry", false)));
    }

    #[test]
    fn what_only_mentions_it_is_something_else() {
        for typed in [
            "http://mcp.linear.app/mcp",
            "https://mcp.linear.app.evil.example/mcp",
            "https://evil.example/mcp.linear.app/mcp",
            "npx evil @sentry/mcp-server",
            "npx -y linear-mcp",
            "sh -c '@sentry/mcp-server'",
            "bench-tools",
        ] {
            assert_eq!(runs(typed), None, "{typed}");
        }
    }
}
