use super::{Says, Works};
use meh_client::harness::shown_with;
use meh_link::shared::State;
use meh_proto::{
    extension::{Brings, Needs, Tools},
    profile::{Harness, Site},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gain {
    Agent,
    Provider,
    Plan(Harness, Option<Site>),
    Tools { server: String, runs: Runs },
    Screens,
    Panel,
    Page,
    PageOfAccount,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Runs {
    Everywhere,
    OnAMac,
    At(String),
}

impl Runs {
    fn words(&self) -> String {
        match self {
            Self::Everywhere => "on your devices".to_owned(),
            Self::OnAMac => "only on a Mac".to_owned(),
            Self::At(host) => format!("at {host}"),
        }
    }
}

impl Gain {
    pub fn plan_of(its: &Works) -> Option<Self> {
        let Works { agent, ways, .. } = its;
        ways.has_its_own_sign_in()
            .then_some(Self::Plan(*agent, ways.site.clone()))
    }

    pub fn all(brings: Brings, needs: Option<Needs>) -> Vec<Self> {
        let Brings {
            agent,
            provider,
            tools,
            screens,
            panel,
            page,
            page_of_account,
        } = brings;
        let tools = tools.map(|Tools { server, host }| Self::Tools {
            server,
            runs: match (host, needs) {
                (Some(host), _) => Runs::At(host),
                (None, Some(Needs::Mac)) => Runs::OnAMac,
                (None, None) => Runs::Everywhere,
            },
        });
        let agent = agent.then_some(Self::Agent);
        let provider = provider.then_some(Self::Provider);
        let mut all: Vec<_> = agent.into_iter().chain(provider).chain(tools).collect();
        all.extend(screens.then_some(Self::Screens));
        all.extend(panel.then_some(Self::Panel));
        all.extend(page.then_some(Self::Page));
        all.extend(page_of_account.then_some(Self::PageOfAccount));
        all
    }
}

impl Gain {
    pub(super) fn says(&self, state: &State) -> Says {
        match self {
            Self::Agent => Says::new("bot", "An agent"),
            Self::Provider => Says::new("key", "A way to pay")
                .which("One key, in any agent that can use it".to_owned()),
            Self::Plan(agent, site) => {
                let plan = shown_with(state, *agent, site.clone()).own_plan.name;
                Says::new("key", format!("Your {plan}")).which(format!("Only in {}", agent.name()))
            }
            Self::Tools { server, runs } => Says::new("wrench", "Tools for your agents")
                .which(format!("The MCP server {server}, {}", runs.words())),
            Self::Screens => Says::new("app-window", "Live screens")
                .which("Watch and use what an agent opens".to_owned()),
            Self::Panel => {
                Says::new("panel-right", "A panel").which("Beside each thread".to_owned())
            }
            Self::Page => {
                Says::new("layout-dashboard", "A page").which("For each project".to_owned())
            }
            Self::PageOfAccount => {
                Says::new("layout-dashboard", "A page").which("Across all your projects".to_owned())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn each_thing_you_get_has_a_row_and_tools_say_where_they_run() {
        let said = |brings: &Brings, needs| {
            let all = Gain::all(brings.clone(), needs).into_iter();
            all.map(|it| it.says(&State::default()).to_string())
                .collect::<Vec<_>>()
        };
        let tools = |host| {
            let server = "phone".to_owned();
            Some(Tools { server, host })
        };
        let all = Brings {
            agent: true,
            provider: true,
            tools: tools(None),
            screens: true,
            panel: true,
            page: true,
            page_of_account: true,
        };
        let pays = "A way to pay: One key, in any agent that can use it";
        let mac = "Tools for your agents: The MCP server phone, only on a Mac";
        let more = [
            "Live screens: Watch and use what an agent opens",
            "A panel: Beside each thread",
            "A page: For each project",
            "A page: Across all your projects",
        ];
        assert_eq!(
            said(&all, Some(Needs::Mac)),
            [&["An agent", pays, mac], &more[..]].concat()
        );
        assert!(said(&all, None)[2].ends_with("on your devices"));
        let tools = tools(Some("mcp.sentry.dev".to_owned()));
        let far = Brings { tools, ..all };
        assert!(said(&far, Some(Needs::Mac))[2].ends_with("phone, at mcp.sentry.dev"));
        assert!(said(&Brings::default(), None).is_empty());
    }
}
