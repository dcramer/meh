use super::{AgentCapabilities, append_detail, permission_line};
use meh_link::{agent_copy::shown_with, api::permissions::Line, shared::State};
use meh_proto::{
    extension::{ExtensionCapabilities, Needs, ToolServer},
    profile::{Harness, OAuthSite},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Capability {
    Agent,
    Provider,
    Plan(Harness, Option<OAuthSite>),
    Tools {
        server: String,
        location: ServerLocation,
    },
    HostedTools,
    Screens,
    Panel,
    Artifact,
    Page,
    AccountPage,
    Widgets,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerLocation {
    AnyDevice,
    MacOnly,
    RemoteHost(String),
}

impl ServerLocation {
    fn description(&self) -> String {
        match self {
            Self::AnyDevice => "on your devices".to_owned(),
            Self::MacOnly => "only on a Mac".to_owned(),
            Self::RemoteHost(host) => format!("at {host}"),
        }
    }
}

impl Capability {
    pub fn plan_for(agent: &AgentCapabilities) -> Option<Self> {
        let AgentCapabilities { harness, ways, .. } = agent;
        ways.has_its_own_sign_in()
            .then_some(Self::Plan(*harness, ways.site.clone()))
    }

    pub fn from_brings(brings: ExtensionCapabilities, platform: Option<Needs>) -> Vec<Self> {
        let ExtensionCapabilities {
            agent,
            provider,
            tools,
            screens,
            panel,
            artifact,
            page,
            page_of_account,
            widgets,
            hosted_tools,
        } = brings;
        let tools = tools.map(|ToolServer { server, host }| Self::Tools {
            server,
            location: match (host, platform) {
                (Some(host), _) => ServerLocation::RemoteHost(host),
                (None, Some(Needs::Mac)) => ServerLocation::MacOnly,
                (None, None) => ServerLocation::AnyDevice,
            },
        });
        let agent = agent.then_some(Self::Agent);
        let provider = provider.then_some(Self::Provider);
        let mut all: Vec<_> = agent.into_iter().chain(provider).chain(tools).collect();
        all.extend(hosted_tools.then_some(Self::HostedTools));
        all.extend(screens.then_some(Self::Screens));
        all.extend(panel.then_some(Self::Panel));
        all.extend(artifact.then_some(Self::Artifact));
        all.extend(page.then_some(Self::Page));
        all.extend(page_of_account.then_some(Self::AccountPage));
        all.extend(widgets.then_some(Self::Widgets));
        all
    }
}

impl Capability {
    pub(super) fn to_line(&self, state: &State) -> Line {
        let (icon, words, detail) = match self {
            Self::Agent => return permission_line("bot", "An agent"),
            Self::Provider => (
                "key",
                "An API provider",
                "One key, in any agent that can use it",
            ),
            Self::Plan(agent, site) => {
                let plan = shown_with(state, *agent, site.clone()).own_plan.name;
                let line = permission_line("key", format!("Your {plan}"));
                return append_detail(line, format!("Only in {}", agent.name()));
            }
            Self::Tools { server, location } => {
                let line = permission_line("wrench", "Tools for your agents");
                return append_detail(
                    line,
                    format!("The MCP server {server}, {}", location.description()),
                );
            }
            Self::HostedTools => ("wrench", "Tools for your agents", "Hosted on your gateway"),
            Self::Screens => (
                "app-window",
                "Live screens",
                "Watch and use what an agent opens",
            ),
            Self::Panel => ("panel-right", "A panel", "Beside each thread"),
            Self::Artifact => ("globe", "Artifact actions", "In each artifact"),
            Self::Page => ("layout-dashboard", "A page", "For each project"),
            Self::AccountPage => ("layout-dashboard", "A page", "Across all your projects"),
            Self::Widgets => (
                "layout-dashboard",
                "Cards in the conversation",
                "Shows tool results inline",
            ),
        };
        append_detail(permission_line(icon, words), detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_render_rows_with_tool_locations() {
        let describe = |brings: &ExtensionCapabilities, platform| {
            let all = Capability::from_brings(brings.clone(), platform).into_iter();
            let all = all.map(|item| item.to_line(&State::default()));
            all.map(|item| match item.more {
                Some(more) => format!("{}: {more}", item.words),
                None => item.words,
            })
            .collect::<Vec<_>>()
        };
        let tools = |host| {
            let server = "phone".to_owned();
            Some(ToolServer { server, host })
        };
        let all = ExtensionCapabilities {
            agent: true,
            provider: true,
            tools: tools(None),
            screens: true,
            panel: true,
            artifact: false,
            page: true,
            page_of_account: true,
            widgets: false,
            hosted_tools: false,
        };
        let pays = "An API provider: One key, in any agent that can use it";
        let mac = "Tools for your agents: The MCP server phone, only on a Mac";
        let more = [
            "Live screens: Watch and use what an agent opens",
            "A panel: Beside each thread",
            "A page: For each project",
            "A page: Across all your projects",
        ];
        assert_eq!(
            describe(&all, Some(Needs::Mac)),
            [&["An agent", pays, mac], &more[..]].concat()
        );
        assert!(describe(&all, None)[2].ends_with("on your devices"));
        let tools = tools(Some("mcp.sentry.dev".to_owned()));
        let remote = ExtensionCapabilities { tools, ..all };
        assert!(describe(&remote, Some(Needs::Mac))[2].ends_with("phone, at mcp.sentry.dev"));
        assert!(describe(&ExtensionCapabilities::default(), None).is_empty());
    }
}
