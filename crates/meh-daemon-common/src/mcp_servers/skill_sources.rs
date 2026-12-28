use super::{ServerConfig, server_names::assign_name, servers_for};
use meh_link::{
    api::{Index, skill_sources::SkillSource},
    shared::{SkillOrigin, State, ToolOwner},
};
use meh_proto::{skills::pack_name, thread::ThreadTarget};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct LabelledServer {
    pub label: String,
    pub serving: ServerConfig,
}

#[derive(Clone, Debug)]
pub struct SkillSourceEntry<'a> {
    pub label: String,
    pub from: SkillOrigin,
    pub serving: Option<ServerConfig>,
    pub is_signed_out: bool,
    pub source: Option<&'a SkillSource>,
}

pub fn strip_mcp_suffix(label: &str) -> &str {
    let is_a_number = |rest: &str| {
        let number = rest.strip_prefix('-').unwrap_or_default();
        rest.is_empty() || number.parse::<usize>().is_ok()
    };
    match label.rsplit_once("-mcp") {
        Some((own, rest)) if is_a_number(rest) => own,
        _ => label,
    }
}

pub fn label_servers(
    state: &State,
    target: impl Into<ThreadTarget>,
    plugins: &BTreeSet<String>,
) -> Vec<LabelledServer> {
    let target = target.into();
    let sources = state.skill_sources();
    let packs = state
        .skills_for(target)
        .filter_map(|repository| sources.get(repository).cloned());
    let mut taken: BTreeSet<_> = packs.chain(plugins.iter().cloned()).collect();
    let mut known = BTreeMap::new();
    let all = servers_for(state, target, vec![], None).into_iter();
    let all = all.filter(|serving| serving.whose().is_some());
    let named = all.map(|serving| {
        let own = assign_name(&serving.name, &serving.leads(), &mut known);
        let own = pack_name(&own);
        let others = (2..).map(|n| format!("{own}-mcp-{n}"));
        let mut names = [own.clone(), format!("{own}-mcp")]
            .into_iter()
            .chain(others);
        let label = names.find(|name| taken.insert(name.clone()));
        LabelledServer {
            label: label.expect("there's always another number"),
            serving,
        }
    });
    named.collect()
}

pub fn list_skill_sources(
    index: &Index,
    target: impl Into<ThreadTarget>,
) -> Vec<SkillSourceEntry<'_>> {
    let target = target.into();
    let labels = index.state.skill_sources();
    let repositories = index.state.skills_for(target).map(|repository| {
        let from = SkillOrigin::Repository(repository.to_owned());
        let source = index.skill_source(&from);
        SkillSourceEntry {
            label: labels[repository].clone(),
            source,
            serving: None,
            is_signed_out: source.is_some_and(|its| its.lacks_its_account),
            from,
        }
    });
    let connectors = label_servers(&index.state, target, &BTreeSet::new()).into_iter();
    let connectors = connectors.filter_map(|LabelledServer { label, serving }| {
        let whose: ToolOwner = serving.whose()?;
        let from = SkillOrigin::Connector(whose);
        Some(SkillSourceEntry {
            label,
            source: index.skill_source(&from),
            serving: Some(serving),
            is_signed_out: index.lacks_its_sign_in(whose),
            from,
        })
    });
    repositories.chain(connectors).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::{Connector, McpServer, Project, ProjectScope, Skills};
    use meh_proto::id::{ConnectorId, ProjectId};

    fn labels(connectors: &[&str], repository: Option<&str>, plugins: &[&str]) -> Vec<String> {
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
                used_in: ProjectScope::default(),
            };
            state.connectors.insert(ConnectorId::made_at(n), connector);
        }
        let repository = repository.map(|its| (its.to_owned(), Skills::default()));
        state.skills.extend(repository);
        state.settle(1);
        let plugins = plugins.iter().map(|name| (*name).to_owned()).collect();
        let all = label_servers(&state, project, &plugins).into_iter();
        all.map(|its| its.label).collect()
    }

    #[test]
    fn skills_are_called_after_their_connector_and_hide_nothing_that_was_there_first() {
        assert_eq!(
            labels(&["Sentry", "Google Drive"], None, &[]),
            ["sentry", "google-drive"]
        );
        assert_eq!(
            labels(
                &["Sentry", "Acme skills", "Acme_skills"],
                Some("acme/skills"),
                &["sentry", "sentry-mcp"]
            ),
            ["sentry-mcp-2", "acme-skills-mcp", "acme-skills-mcp-2"]
        );
    }
}
