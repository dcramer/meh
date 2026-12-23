use super::{UNCOMMITTED, make_a_plugin};
use crate::{
    adapter::skills::{BY_ITSELF, IN_A_PLUGIN},
    connectors::{
        Serving,
        given::{Given, given, labelled, without_a_number},
    },
    desk::Desk,
    harness::on_device,
    packs::{about::for_agents_at_most, sum_of},
    proxy::skills::TOOL,
    words::say,
};
use meh_link::{
    servers::{CONNECTORS, as_agents_know},
    shared::SkillsFrom,
};
use meh_proto::{
    content::Block,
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
pub struct OfRepository {
    pub repository: String,
    pub source: String,
    pub sum: String,
    pub name: String,
    pub about: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Offered {
    Connector(Box<Given>),
    Repository(OfRepository),
}

impl Offered {
    pub fn called(&self) -> String {
        match self {
            Self::Connector(its) => its.called(),
            Self::Repository(its) => format!("{}:{}", its.source, its.name),
        }
    }

    pub fn asked_for_as(&self) -> String {
        match self {
            Self::Connector(its) => its.called(),
            Self::Repository(its) => format!("{}:{}", its.repository, its.name),
        }
    }

    pub fn source(&self) -> Option<SkillsFrom> {
        match self {
            Self::Connector(its) => its.serving.whose().map(SkillsFrom::Connector),
            Self::Repository(its) => Some(SkillsFrom::Repository(its.repository.clone())),
        }
    }

    pub fn from(&self) -> String {
        match self {
            Self::Connector(its) => format!("{CONNECTOR}{}", its.serving.name),
            Self::Repository(its) => format!("{REPOSITORY}{}", its.repository),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Connector(its) => &its.is.name,
            Self::Repository(its) => &its.name,
        }
    }

    pub(super) fn folder(&self) -> String {
        match self {
            Self::Connector(its) => folder_of(&its.serving),
            Self::Repository(its) => {
                let sum = sum_of(its.repository.as_bytes());
                format!("{}-{}", pack_name(&its.repository), &sum[..SUM])
            }
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Connector(its) => its.label.clone(),
            Self::Repository(its) => its.source.clone(),
        }
    }

    pub fn what_for(&self) -> &str {
        match self {
            Self::Connector(its) => &its.is.about,
            Self::Repository(its) => &its.about,
        }
    }

    fn about(&self) -> String {
        for_agents_at_most(&format!("From {}. {}", self.from(), self.what_for()))
    }

    fn shown(&self) -> Skill {
        Skill {
            name: self.called(),
            ..Skill::default()
        }
    }

    fn is_exactly(&self, Sought { source, which }: Sought) -> bool {
        match (self, which) {
            (Self::Repository(its), Which::Name(name)) => {
                let is_from = |source: &str| source.eq_ignore_ascii_case(&its.repository);
                its.name == name && source.is_some_and(is_from)
            }
            (Self::Connector(its), Which::Address(uri)) => {
                let is_from = |source: &str| {
                    without_a_number(&pack_name(source)) == without_a_number(&its.label)
                };
                its.uri == uri && source.is_none_or(is_from)
            }
            _ => false,
        }
    }

    fn is_called_so_elsewhere(&self, name: &str) -> bool {
        matches!(self, Self::Connector(its) if its.is_called_so_elsewhere(name))
    }

    fn stand_ins(&self) -> [(&'static str, String); 2] {
        [
            (IN_A_PLUGIN, self.stand_in(self.name())),
            (BY_ITSELF, self.stand_in(&self.called())),
        ]
    }

    fn stand_in(&self, name: &str) -> String {
        let (name, about, from) = (json!(name), json!(self.about()), self.from());
        format!(
            "---\nname: {name}\ndescription: {about}\n---\n\n\
             This skill is from {from}, and only this stand-in is on disk. Before you do \
             anything else, get it with the tool `{TOOL}` of the MCP server `{CONNECTORS}`:\n\n\
             {}\n\n\
             Then do what it says. If that fails, say why, and don't guess what the skill would \
             say.\n",
            json!({"skill": self.asked_for_as()})
        )
    }
}

pub(super) fn is_a_stand_in(skill: &Skill) -> bool {
    let from = skill.about.strip_prefix("From ").unwrap_or_default();
    skill.name.contains(':')
        && [CONNECTOR, REPOSITORY]
            .iter()
            .any(|it| from.starts_with(it))
}

pub(super) fn folder_of(serving: &Serving) -> String {
    let leads = serving.leads();
    let sum = match serving.signs_in() {
        true => sum_of(format!("{leads} signed in").as_bytes()),
        false => sum_of(leads.as_bytes()),
    };
    format!("{}-{}", as_agents_know(&serving.name), &sum[..SUM])
}

fn put_stand_ins(all: &[&Offered], label: &str, sum: &str, folder: &Path) -> io::Result<()> {
    for its in all {
        for (root, stand_in) in its.stand_ins() {
            let skill = folder.join(root).join(its.name());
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
        let is_from = |its: &Offered| connector.as_ref().is_none_or(|label| its.label() == *label);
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

impl Desk {
    fn plugins(&self, project: ProjectId) -> BTreeSet<String> {
        let checkout = self.0.held.lock().unwrap().checkouts.get(&project).cloned();
        let in_the_project = Harness::IN_MEH.into_iter().filter_map(|of| {
            let folder = on_device(of).folder_in_a_project()?;
            Some(on_device(of).plugins_in(&checkout.as_ref()?.join(folder)))
        });
        let all = in_the_project.flatten();
        all.chain([UNCOMMITTED.to_owned()]).collect()
    }

    fn given_by_connectors(&self, project: ProjectId) -> Vec<Given> {
        let state = self.state();
        let has_any = state.agreed_skills.values().any(|its| !its.is_empty());
        if !has_any {
            return vec![];
        }
        let mut all = given(&state, project, &self.plugins(project));
        all.retain(|its| !self.lacks_something(&its.serving));
        all
    }

    fn every_skill_offered(&self, project: ProjectId) -> Vec<Offered> {
        let known = self.0.skills.known.lock().unwrap().of(project);
        let known = known.into_iter().map(Offered::Repository);
        let given = self.given_by_connectors(project).into_iter();
        let given = given.map(|its| Offered::Connector(Box::new(its)));
        known.chain(given).collect()
    }

    pub fn skills_offered(&self, project: ProjectId) -> Vec<Offered> {
        first_of_each_name(self.every_skill_offered(project))
    }

    pub fn skill_offered_as(&self, project: ProjectId, name: &str) -> Option<Offered> {
        let connectors = labelled(&self.state(), project, &self.plugins(project));
        let labels = connectors.into_iter().map(|its| its.label).collect();
        offered_as(self.every_skill_offered(project), &labels, name)
    }

    pub(super) async fn skill_stand_ins(&self, project: ProjectId) -> Vec<Result<PathBuf, String>> {
        let all = self.skills_offered(project);
        let mut by_label: BTreeMap<String, Vec<&Offered>> = BTreeMap::new();
        for its in &all {
            by_label.entry(its.label()).or_default().push(its);
        }
        let mut ready = vec![];
        for (label, all) in by_label {
            let texts: Vec<_> = all.iter().map(|its| its.stand_ins()).collect();
            let sum = sum_of(json!([label, texts]).to_string().as_bytes());
            let name = format!("{label}-{}", &sum[..SUM]);
            let put = async |folder: &Path| put_stand_ins(&all, &label, &sum, folder).map_err(say);
            ready.push(self.0.skills.laid_out(&name, put).await);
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
        let texts = said.iter().filter_map(|block| match block {
            Block::Text { text } => Some(text),
            _ => None,
        });
        let names: BTreeSet<_> = texts
            .flat_map(|text| named(text))
            .map(|(_, it)| it)
            .collect();
        if names.is_empty() {
            return None;
        }
        let began_with = self.0.skills.began_with.lock().unwrap();
        let began_with = began_with.get(&thread).cloned()?;
        let project = self.0.worker.project(thread).ok()?;
        let lines = names.into_iter().filter_map(|name| {
            let its = self.skill_offered_as(project, name)?;
            let knows_the_name = name == its.called() || name == its.name();
            if knows_the_name && began_with.contains(&(its.called(), its.asked_for_as())) {
                return None;
            }
            Some(format!(
                "{name} is a skill. If you don't have it, since it was turned on after you were \
                 started, get it with the tool {TOOL} of the MCP server {CONNECTORS}, as {}.",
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
    use crate::{
        adapter::skills::{in_packs, own_names},
        packs::about::LONGEST_FOR_AGENTS,
    };
    use meh_link::shared::{AgreedSkill, Connector, McpServer, UsedIn};
    use meh_proto::id::ConnectorId;

    fn why() -> String {
        format!("Say \"why\": {}", "long ".repeat(400))
    }

    fn of_a_connector() -> Offered {
        let connector = Connector {
            name: "Sentry".into(),
            server: McpServer::Http {
                url: "https://mcp.example.com".into(),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
            used_in: UsedIn::default(),
        };
        Offered::Connector(Box::new(Given {
            label: "sentry".into(),
            serving: Serving::connector(ConnectorId::made_at(1), &connector),
            uri: "skill://debug-issue/SKILL.md".into(),
            is: AgreedSkill {
                name: "debug-issue".into(),
                about: why(),
                ..AgreedSkill::default()
            },
        }))
    }

    #[test]
    fn a_name_never_leads_to_another_connector_than_the_one_thats_called_so() {
        let its = || match of_a_connector() {
            Offered::Connector(mut its) => {
                its.label = "sentry-mcp".into();
                Offered::Connector(its)
            }
            other => other,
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

    fn of_a_repository() -> Offered {
        Offered::Repository(OfRepository {
            repository: "acme/skills".into(),
            source: "acme-skills".into(),
            sum: sum_of(b"it"),
            name: "ship".into(),
            about: why(),
        })
    }

    #[test]
    fn an_agent_sees_what_a_skill_is_for_and_how_to_get_it_wherever_its_from() {
        for (its, called, asked_for_as, from) in [
            (
                of_a_connector(),
                "sentry:debug-issue",
                "sentry:debug-issue",
                "the connector Sentry",
            ),
            (
                of_a_repository(),
                "acme-skills:ship",
                "acme/skills:ship",
                "the repository acme/skills",
            ),
        ] {
            let folder = meh_testing::Folder::new();
            put_stand_ins(&[&its], &its.label(), &sum_of(b"it"), &folder).unwrap();
            let listed = in_packs(&[folder.join("")]);
            assert_eq!(listed[0].name, called);
            let about = &listed[0].about;
            let begins = format!("From {from}. Say \"why\": long");
            assert!(about.starts_with(&begins), "{about}");
            assert!(is_a_stand_in(&listed[0]));
            let by_itself = own_names(&[folder.join("")]);
            assert_eq!(by_itself[called], called, "nothing else puts it apart");
            let sheet = folder.join(BY_ITSELF).join(its.name());
            let sheet = fs::read_to_string(sheet.join("SKILL.md")).unwrap();
            assert!(sheet.contains(&json!({"skill": asked_for_as}).to_string()));
            let mut lines = sheet.lines();
            let said = lines.find_map(|line| line.strip_prefix("description: "));
            let said: String = serde_json::from_str(said.unwrap()).unwrap();
            let length = said.chars().count();
            assert!((LONGEST_FOR_AGENTS - 10..=LONGEST_FOR_AGENTS).contains(&length));
        }
    }

    #[test]
    fn a_skill_of_the_project_isnt_a_stand_in() {
        let skill = |name: &str, about: &str| Skill {
            name: name.into(),
            about: about.into(),
            ..Skill::default()
        };
        assert!(!is_a_stand_in(&skill("look", "From the connector x")));
        assert!(!is_a_stand_in(&skill("team:look", "From the top")));
    }
}
