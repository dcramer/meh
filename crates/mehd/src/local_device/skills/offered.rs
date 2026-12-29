use super::{UNCOMMITTED, make_a_plugin};
use crate::{
    adapter::skills::{BY_ITSELF, IN_A_PLUGIN},
    harness::on_device,
    local_device::LocalDevice,
    mcp_proxy::skills::TOOL,
};
use meh_daemon_common::{
    formatting::error_string,
    mcp_servers::{
        ServerConfig,
        skill_sources::{LabelledServer, label_servers, strip_mcp_suffix},
    },
    packs::{frontmatter::for_agents_at_most, sum_of},
};
use meh_link::{
    api::gateway_rpc::GivenSkill,
    servers::{MEH, as_agents_know},
    shared::SkillOrigin,
};
use meh_proto::{
    content::{Block, texts},
    id::{ProjectId, ThreadId},
    profile::Harness,
    skills::{Skill, Sought, Which, called, named, pack_name},
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

const SUM: usize = 16;
const CONNECTOR: &str = "the connector ";
const REPOSITORY: &str = "the repository ";

#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub label: String,
    pub serving: Option<ServerConfig>,
    pub is: GivenSkill,
}

impl Offered {
    pub fn called(&self) -> String {
        format!("{}:{}", self.label, self.is.name)
    }

    pub fn asked_for_as(&self) -> String {
        match &self.is.from {
            SkillOrigin::Connector(_) => self.called(),
            SkillOrigin::Repository(repository) => format!("{repository}:{}", self.is.name),
        }
    }

    pub fn from(&self) -> String {
        match (&self.is.from, &self.serving) {
            (SkillOrigin::Repository(repository), _) => format!("{REPOSITORY}{repository}"),
            (_, Some(serving)) => format!("{CONNECTOR}{}", serving.name),
            (_, None) => format!("{CONNECTOR}{}", self.label),
        }
    }

    pub(super) fn folder(&self) -> String {
        let named = match (&self.is.from, &self.serving) {
            (SkillOrigin::Repository(repository), _) => pack_name(repository),
            (_, serving) => {
                let name = serving.as_ref().map_or(&self.label, |its| &its.name);
                as_agents_know(name)
            }
        };
        let sum = sum_of(self.is.from.to_string().as_bytes());
        format!("{named}-{}", &sum[..SUM])
    }

    fn about(&self) -> String {
        for_agents_at_most(&self.is.about)
    }

    fn shown(&self) -> Skill {
        Skill {
            name: self.called(),
            ..Skill::default()
        }
    }

    fn is_exactly(&self, Sought { source, which }: Sought) -> bool {
        match (&self.is.from, which) {
            (SkillOrigin::Repository(repository), Which::Name(name)) => {
                let is_from = |source: &str| source.eq_ignore_ascii_case(repository);
                self.is.name == name && source.is_some_and(is_from)
            }
            (SkillOrigin::Connector(_), Which::Address(uri)) => {
                let is_from = |source: &str| {
                    strip_mcp_suffix(&pack_name(source)) == strip_mcp_suffix(&self.label)
                };
                self.is.id == uri && source.is_none_or(is_from)
            }
            _ => false,
        }
    }

    fn is_called_so_elsewhere(&self, name: &str) -> bool {
        self.serving.is_some()
            && name.rsplit_once(':').is_some_and(|(label, short)| {
                short == self.is.name && strip_mcp_suffix(label) == strip_mcp_suffix(&self.label)
            })
    }

    fn stand_ins(&self) -> [(&'static str, String); 2] {
        [
            (IN_A_PLUGIN, self.stand_in(&self.is.name)),
            (BY_ITSELF, self.stand_in(&self.called())),
        ]
    }

    fn stand_in(&self, name: &str) -> String {
        let (name, about, from) = (json!(name), json!(self.about()), self.from());
        format!(
            "---\nname: {name}\ndescription: {about}\n---\n\n\
             This skill is from {from}, and only this stand-in is on disk. Before you do \
             anything else, get it with the tool `{TOOL}` of the MCP server `{MEH}`:\n\n\
             {}\n\n\
             Then do what it says. If that fails, say why, and don't guess what the skill would \
             say.\n",
            json!({"skill": self.asked_for_as()})
        )
    }
}

fn put_stand_ins(all: &[&Offered], label: &str, sum: &str, folder: &Path) -> io::Result<()> {
    for its in all {
        for (root, stand_in) in its.stand_ins() {
            let skill = folder.join(root).join(&its.is.name);
            fs::create_dir_all(&skill)?;
            fs::write(skill.join("SKILL.md"), stand_in)?;
        }
    }
    let about = format!("Skills from {}", all[0].from());
    make_a_plugin(folder, label, &about, sum)
}

fn first_of_each_name(mut all: Vec<Offered>) -> Vec<Offered> {
    let mut names = BTreeSet::new();
    all.retain(|its| names.insert(its.called()));
    all
}

fn offered_as(all: Vec<Offered>, connectors: &BTreeSet<String>, name: &str) -> Option<Offered> {
    let sought = Sought::from(name);
    let of_one_repository = sought.source.is_some_and(|source| source.contains('/'));
    let source = sought.source.filter(|_| !of_one_repository).map(pack_name);
    let connector = source.filter(|source| connectors.contains(source));
    if of_one_repository || matches!(sought.which, Which::Address(_)) {
        let is_from = |its: &Offered| connector.as_ref().is_none_or(|label| its.label == *label);
        let mut its = all
            .into_iter()
            .filter(|its| its.is_exactly(sought) && is_from(its));
        return its.next().filter(|_| its.next().is_none());
    }
    let mut all = first_of_each_name(all);
    let shown: Vec<_> = all.iter().map(Offered::shown).collect();
    let its = called(name, &shown).map(|its| its.name.clone());
    let as_elsewhere = || {
        let mut its = all.iter().filter(|its| its.is_called_so_elsewhere(name));
        its.next()
            .filter(|_| connector.is_none() && its.next().is_none())
            .map(Offered::called)
    };
    let its = its.or_else(as_elsewhere)?;
    let at = all.iter().position(|offered| offered.called() == its)?;
    Some(all.swap_remove(at))
}

impl LocalDevice {
    fn plugins(&self, project: ProjectId) -> BTreeSet<String> {
        let checkout = self.0.held.lock().unwrap().checkouts.of(project).cloned();
        let in_the_project = Harness::IN_MEH.into_iter().filter_map(|of| {
            let folder = on_device(of).folder_in_a_project()?;
            Some(on_device(of).plugins_in(&checkout.as_ref()?.join(folder)))
        });
        let all = in_the_project.flatten();
        all.chain([UNCOMMITTED.to_owned()]).collect()
    }

    fn every_skill_offered(&self, project: ProjectId) -> Vec<Offered> {
        let known = self.0.skills.known.lock().unwrap().clone();
        let mut all = known.of(project);
        let is_a_connectors = |its: &GivenSkill| matches!(its.from, SkillOrigin::Connector(_));
        if !known.given.iter().any(is_a_connectors) {
            return all;
        }
        for LabelledServer { label, serving } in self.connectors_labelled(project) {
            let Some(whose) = serving.whose().filter(|_| !self.lacks_something(&serving)) else {
                continue;
            };
            let its = known.from(SkillOrigin::Connector(whose));
            all.extend(its.map(|is| Offered {
                label: label.clone(),
                serving: Some(serving.clone()),
                is: is.clone(),
            }));
        }
        all
    }

    fn connectors_labelled(&self, project: ProjectId) -> Vec<LabelledServer> {
        label_servers(&self.state(), project, &self.plugins(project))
    }

    pub fn skills_offered(&self, project: ProjectId) -> Vec<Offered> {
        first_of_each_name(self.every_skill_offered(project))
    }

    pub fn skill_offered_as(&self, project: ProjectId, name: &str) -> Option<Offered> {
        let connectors = self.connectors_labelled(project);
        let labels = connectors.into_iter().map(|its| its.label).collect();
        offered_as(self.every_skill_offered(project), &labels, name)
    }

    pub(super) async fn skill_stand_ins(&self, project: ProjectId) -> Vec<Result<PathBuf, String>> {
        let all = self.skills_offered(project);
        let mut by_label: BTreeMap<String, Vec<&Offered>> = BTreeMap::new();
        for its in &all {
            by_label.entry(its.label.clone()).or_default().push(its);
        }
        let mut ready = vec![];
        for (label, all) in by_label {
            let texts: Vec<_> = all.iter().map(|its| its.stand_ins()).collect();
            let sum = sum_of(json!([label, texts]).to_string().as_bytes());
            let name = format!("{label}-{}", &sum[..SUM]);
            let put = async |folder: &Path| {
                put_stand_ins(&all, &label, &sum, folder).map_err(error_string)
            };
            ready.push(self.0.skills.materialized(&name, put).await);
        }
        ready
    }

    pub(super) fn begins_with_whats_on(&self, thread: ThreadId, project: ProjectId) {
        let on = self
            .skills_offered(project)
            .iter()
            .map(|its| (its.called(), its.asked_for_as()))
            .collect();
        let mut all = self.0.skills.began_with.lock().unwrap();
        all.insert(thread, on);
    }

    pub fn about_skills(&self, thread: ThreadId, said: &[Block]) -> Option<String> {
        let names: BTreeSet<_> = texts(said).flat_map(named).map(|(_, it)| it).collect();
        if names.is_empty() {
            return None;
        }
        let began_with = self.0.skills.began_with.lock().unwrap();
        let began_with = began_with.get(&thread).cloned()?;
        let project = self.0.worker.project(thread).ok()?;
        let lines = names.into_iter().filter_map(|name| {
            let its = self.skill_offered_as(project, name)?;
            let knows_the_name = name == its.called() || name == its.is.name;
            if knows_the_name && began_with.contains(&(its.called(), its.asked_for_as())) {
                return None;
            }
            Some(format!(
                "{name} is a skill. If you don't have it, since it was turned on after you were \
                 started, get it with the tool {TOOL}, as {}.",
                json!({"skill": its.asked_for_as()})
            ))
        });
        let lines: Vec<_> = lines.collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::skills::{in_packs, own_names};
    use meh_daemon_common::packs::frontmatter::LONGEST_FOR_AGENTS;
    use meh_link::shared::{Connector, McpServer, ProjectScope};
    use meh_proto::id::ConnectorId;

    fn why() -> String {
        let begins = "Say \"why\": it's\nlong. ";
        format!("{begins}{}", "x".repeat(LONGEST_FOR_AGENTS - begins.len()))
    }

    fn of_a_connector() -> Offered {
        let connector = Connector {
            name: "Sentry".into(),
            server: McpServer::Http {
                url: "https://mcp.example.com".into(),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
            used_in: ProjectScope::default(),
        };
        let id = ConnectorId::made_at(1);
        Offered {
            label: "sentry".into(),
            serving: Some(ServerConfig::from_connector(id, &connector)),
            is: GivenSkill {
                from: SkillOrigin::Connector(id.into()),
                id: "skill://debug-issue/SKILL.md".into(),
                name: "debug-issue".into(),
                about: why(),
                sum: sum_of(b"it"),
            },
        }
    }

    #[test]
    fn a_name_never_leads_to_another_connector_than_the_one_thats_called_so() {
        let its = || Offered {
            label: "sentry-mcp".into(),
            ..of_a_connector()
        };
        let finds = |connectors: &[&str], name: &str| {
            let connectors = connectors.iter().map(|it| (*it).to_owned()).collect();
            offered_as(vec![its()], &connectors, name).is_some()
        };
        for name in ["sentry:debug-issue", "sentry:skill://debug-issue/SKILL.md"] {
            assert!(finds(&["sentry-mcp"], name), "it's called so elsewhere");
            assert!(!finds(&["sentry", "sentry-mcp"], name), "{name}");
        }
        assert!(finds(&["sentry", "sentry-mcp"], "sentry-mcp:debug-issue"));
    }

    #[test]
    fn a_skill_is_known_by_what_its_called_where_something_else_was_there_first() {
        let its = of_a_connector();
        for (name, is_it) in [
            ("sentry:debug-issue", true),
            ("sentry-mcp:debug-issue", true),
            ("sentry-mcp-2:debug-issue", true),
            ("debug-issue", false),
            ("sentry-mcp:billing", false),
            ("sentry-mcp-x:debug-issue", false),
            ("acme:debug-issue", false),
        ] {
            assert_eq!(its.is_called_so_elsewhere(name), is_it, "{name}");
        }
    }

    fn of_a_repository() -> Offered {
        Offered {
            label: "acme-skills".into(),
            serving: None,
            is: GivenSkill {
                from: SkillOrigin::Repository("acme/skills".into()),
                id: "ship".into(),
                name: "ship".into(),
                about: why(),
                sum: sum_of(b"it"),
            },
        }
    }

    #[test]
    fn an_agent_sees_what_a_skill_is_for_and_how_to_get_it_wherever_its_from() {
        for (its, called, asked_for_as) in [
            (of_a_connector(), "sentry:debug-issue", "sentry:debug-issue"),
            (of_a_repository(), "acme-skills:ship", "acme/skills:ship"),
        ] {
            let folder = meh_testing::TestDir::new();
            put_stand_ins(&[&its], &its.label, &sum_of(b"it"), &folder).unwrap();
            let listed = in_packs(&[folder.join("")]);
            assert_eq!(listed[0].name, called);
            let by_itself = own_names(&[folder.join("")]);
            assert_eq!(by_itself[called], called, "nothing else puts it apart");
            let sheet = folder.join(BY_ITSELF).join(&its.is.name);
            let sheet = fs::read_to_string(sheet.join("SKILL.md")).unwrap();
            assert!(sheet.contains(&json!({"skill": asked_for_as}).to_string()));
            let mut lines = sheet.lines();
            let said = lines.find_map(|line| line.strip_prefix("description: "));
            let said: String = serde_json::from_str(said.unwrap()).unwrap();
            assert_eq!(said, why(), "an agent chooses by its own words");
        }
    }
}
