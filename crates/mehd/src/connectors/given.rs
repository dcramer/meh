use super::{Serving, serving};
use crate::proxy::names;
use meh_link::{
    api::{Index, OffSkill, connector_skills::Standing},
    shared::{AgreedSkill, State, Whose},
};
use meh_proto::{
    id::ProjectId,
    skills::{Skill, pack_name},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Labelled {
    pub label: String,
    pub serving: Serving,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Given {
    pub label: String,
    pub serving: Serving,
    pub uri: String,
    pub is: AgreedSkill,
}

impl Given {
    pub fn called(&self) -> String {
        format!("{}:{}", self.label, self.is.name)
    }

    pub fn is_called_so_elsewhere(&self, name: &str) -> bool {
        name.rsplit_once(':').is_some_and(|(label, short)| {
            short == self.is.name && without_a_number(label) == without_a_number(&self.label)
        })
    }

    pub fn shown(&self) -> Skill {
        Skill {
            name: self.called(),
            about: self.is.about.clone(),
            ..Skill::default()
        }
    }
}

pub fn without_a_number(label: &str) -> &str {
    let is_a_number = |rest: &str| {
        let number = rest.strip_prefix('-').unwrap_or_default();
        rest.is_empty() || number.parse::<usize>().is_ok()
    };
    match label.rsplit_once("-mcp") {
        Some((own, rest)) if is_a_number(rest) => own,
        _ => label,
    }
}

pub fn labelled(state: &State, project: ProjectId, plugins: &BTreeSet<String>) -> Vec<Labelled> {
    let sources = state.skill_sources();
    let packs = state
        .skills_for(project)
        .filter_map(|(repository, _)| sources.get(repository).cloned());
    let mut taken: BTreeSet<_> = packs.chain(plugins.iter().cloned()).collect();
    let mut known = BTreeMap::new();
    let all = serving(state, project, vec![], None).into_iter();
    let all = all.filter(|serving| serving.whose().is_some());
    let named = all.map(|serving| {
        let own = names::kept(&serving.name, &serving.leads(), &mut known);
        let own = pack_name(&own);
        let others = (2..).map(|n| format!("{own}-mcp-{n}"));
        let mut names = [own.clone(), format!("{own}-mcp")]
            .into_iter()
            .chain(others);
        let label = names.find(|name| taken.insert(name.clone()));
        Labelled {
            label: label.expect("there's always another number"),
            serving,
        }
    });
    named.collect()
}

pub fn given(state: &State, project: ProjectId, plugins: &BTreeSet<String>) -> Vec<Given> {
    let all = labelled(state, project, plugins).into_iter();
    let all = all.flat_map(|Labelled { label, serving }| {
        let whose = serving.whose().into_iter();
        let its = whose.flat_map(|whose| state.agreed_skills_of(whose));
        let its = its.filter(|(_, is)| is.is_on());
        let given = its.map(|(uri, is)| Given {
            label: label.clone(),
            serving: serving.clone(),
            uri: uri.to_owned(),
            is: is.clone(),
        });
        given.collect::<Vec<_>>()
    });
    all.collect()
}

pub fn that_are_off(
    index: &Index,
    project: ProjectId,
    plugins: &BTreeSet<String>,
) -> Vec<OffSkill> {
    let all = labelled(&index.state, project, plugins);
    let all = all.into_iter().filter_map(|its| {
        let whose = its.serving.whose()?;
        if index.lacks_its_sign_in(whose) {
            return None;
        }
        let state = match whose {
            Whose::Connector(id) => index.connectors.get(&id),
            Whose::Extension(id) => index.services.get(id.as_str()),
        };
        let skills = state?.skills.iter().filter_map(|skill| {
            let has_changed = match skill.standing {
                Standing::Off => false,
                Standing::Changed { .. } => true,
                Standing::On | Standing::CantBeUsed => return None,
            };
            Some(OffSkill {
                connector: whose,
                uri: skill.uri.clone(),
                name: format!("{}:{}", its.label, skill.name),
                about: skill.about.clone(),
                has_changed,
            })
        });
        Some(skills.collect::<Vec<_>>())
    });
    all.flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::{Connector, McpServer, Project, Skills, UsedIn};
    use meh_proto::{id::ConnectorId, skills::Picked};

    fn with(connectors: &[&str]) -> (State, ProjectId) {
        let (mut state, project) = (State::default(), ProjectId::made_at(1));
        state.projects.insert(project, Project::default());
        for (n, name) in (1..).zip(connectors) {
            let connector = Connector {
                name: (*name).to_owned(),
                server: McpServer::Http {
                    url: format!("https://{n}.example.com/mcp"),
                    secrets: BTreeMap::new(),
                    sign_in: false,
                },
                used_in: UsedIn::default(),
            };
            let id = ConnectorId::made_at(n);
            state.connectors.insert(id, connector);
            let on = AgreedSkill {
                name: "refunds".into(),
                ..AgreedSkill::default()
            };
            let changed = AgreedSkill {
                name: "billing".into(),
                changed_ms: Some(1),
                ..AgreedSkill::default()
            };
            let its = [("a".to_owned(), on), ("b".to_owned(), changed)];
            state.agreed_skills.insert(id.into(), its.into());
        }
        state.settle(1);
        (state, project)
    }

    fn called((state, project): &(State, ProjectId), plugins: &[&str]) -> Vec<String> {
        let plugins = plugins.iter().map(|name| (*name).to_owned()).collect();
        let all = given(state, *project, &plugins).into_iter();
        all.map(|its| its.called()).collect()
    }

    #[test]
    fn a_skill_is_called_after_its_connector_and_only_while_its_on() {
        let state = with(&["Sentry", "Google Drive"]);
        assert_eq!(
            called(&state, &[]),
            ["sentry:refunds", "google-drive:refunds"]
        );
    }

    #[test]
    fn nothing_that_was_there_first_is_hidden() {
        let mut state = with(&["Sentry", "Acme skills", "Acme_skills"]);
        let repository = "acme/skills".to_owned();
        let skills = Skills {
            picked: Picked::All,
            ..Skills::default()
        };
        state.0.skills.insert(repository, skills);
        assert_eq!(
            called(&state, &["sentry", "sentry-mcp"]),
            [
                "sentry-mcp-2:refunds",
                "acme-skills-mcp:refunds",
                "acme-skills-mcp-2:refunds"
            ]
        );
    }

    #[test]
    fn a_skill_is_known_by_what_its_called_where_something_else_was_there_first() {
        let (state, project) = with(&["Sentry"]);
        let its = &given(&state, project, &BTreeSet::new())[0];
        for name in [
            "sentry:refunds",
            "sentry-mcp:refunds",
            "sentry-mcp-2:refunds",
        ] {
            assert!(its.is_called_so_elsewhere(name), "{name}");
        }
        for name in [
            "refunds",
            "sentry-mcp:billing",
            "sentry-mcp-x:refunds",
            "acme:refunds",
        ] {
            assert!(!its.is_called_so_elsewhere(name), "{name}");
        }
    }
}
