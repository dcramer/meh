use super::{
    KEEP_UNUSED,
    kept::{Held, Kept, forget_unused},
    make_a_plugin,
    uncommitted::UNCOMMITTED,
};
use crate::{
    connectors::{
        Serving,
        given::{Given, given},
    },
    desk::Desk,
    harness::on_device,
    packs::sum_of,
    proxy::skills::TOOL,
    words::say,
};
use meh_link::servers::{CONNECTORS, as_agents_know};
use meh_proto::{
    content::Block,
    id::{ProjectId, ThreadId},
    profile::Harness,
    skills::{Skill, called, named},
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

const LONGEST_ABOUT: usize = 1000;
const SUM: usize = 16;
const FROM: &str = "From the connector ";
const MOST_KEPT: u64 = 1024 * 1024 * 1024;
const IN_ITS_FILES: &str = "skills";

pub(super) fn is_a_connectors(skill: &Skill) -> bool {
    skill.name.contains(':') && skill.about.starts_with(FROM)
}

fn about(its: &Given) -> String {
    let all = format!("{FROM}{}. {}", its.serving.name, its.is.about);
    all.chars().take(LONGEST_ABOUT).collect()
}

fn stub(its: &Given) -> String {
    let (name, about, called) = (json!(its.is.name), json!(about(its)), its.called());
    let from = &its.serving.name;
    format!(
        "---\nname: {name}\ndescription: {about}\n---\n\n\
         This skill is kept by the connector {from}, over MCP, and only this stand-in is on disk. \
         Before you do anything else, get it with the tool `{TOOL}` of the MCP server \
         `{CONNECTORS}`:\n\n\
         {}\n\n\
         Then do what it says. If that fails, say why, and don't guess what the skill would say.\n",
        json!({"skill": called})
    )
}

fn put_stubs(all: &[&Given], label: &str, sum: &str, folder: &Path) -> io::Result<()> {
    for root in ["skills", ".agents/skills"] {
        for its in all {
            let skill = folder.join(root).join(&its.is.name);
            fs::create_dir_all(&skill)?;
            fs::write(skill.join("SKILL.md"), stub(its))?;
        }
    }
    let about = format!("Skills from the connector {}", all[0].serving.name);
    make_a_plugin(folder, label, &about, sum)
}

fn folder_of(serving: &Serving) -> String {
    let sum = sum_of(serving.leads().as_bytes());
    format!("{}-{}", as_agents_know(&serving.name), &sum[..SUM])
}

impl Desk {
    fn plugins(&self, project: ProjectId) -> BTreeSet<String> {
        let checkout = self.0.held.lock().unwrap().checkouts.get(&project).cloned();
        let in_the_project = Harness::ALL.into_iter().filter_map(|of| {
            let folder = on_device(of).folder_in_a_project()?;
            Some(on_device(of).plugins_in(&checkout.as_ref()?.join(folder)))
        });
        let all = in_the_project.flatten();
        all.chain([UNCOMMITTED.to_owned()]).collect()
    }

    pub fn given(&self, project: ProjectId) -> Vec<Given> {
        let state = self.state();
        let has_any = state.agreed_skills.values().any(|its| !its.is_empty());
        if !has_any {
            return vec![];
        }
        let mut all = given(&state, project, &self.plugins(project));
        all.retain(|its| !self.lacks_something(&its.serving));
        all
    }

    pub fn given_as(&self, project: ProjectId, name: &str) -> Option<Given> {
        let mut all = self.given(project);
        let shown: Vec<_> = all.iter().map(Given::shown).collect();
        let its = called(name, &shown).map(|its| its.name.clone());
        let as_elsewhere = || {
            let mut its = all.iter().filter(|its| its.is_called_so_elsewhere(name));
            its.next()
                .filter(|_| its.next().is_none())
                .map(Given::called)
        };
        let its = its.or_else(as_elsewhere)?;
        let at = all.iter().position(|given| given.called() == its)?;
        Some(all.swap_remove(at))
    }

    pub(super) async fn connector_skills(
        &self,
        project: ProjectId,
    ) -> Vec<Result<PathBuf, String>> {
        let all = self.given(project);
        let mut by_label: BTreeMap<&str, Vec<&Given>> = BTreeMap::new();
        for its in &all {
            by_label.entry(&its.label).or_default().push(its);
        }
        let mut ready = vec![];
        for (label, all) in by_label {
            let stubs: Vec<_> = all.iter().map(|its| stub(its)).collect();
            let sum = sum_of(json!([label, stubs]).to_string().as_bytes());
            let name = format!("{label}-{}", &sum[..SUM]);
            let put = async |folder: &Path| put_stubs(&all, label, &sum, folder).map_err(say);
            ready.push(self.0.skills.laid_out(&name, put).await);
        }
        ready
    }

    pub(super) fn begins_with_whats_on(&self, thread: ThreadId, project: ProjectId) {
        let on = self.given(project).iter().map(Given::called).collect();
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
            let its = self.given_as(project, name)?;
            let knows_the_name = name == its.called() || name == its.is.name;
            if knows_the_name && began_with.contains(&its.called()) {
                return None;
            }
            Some(format!(
                "{name} is a skill. If you don't have it, since it was turned on after you were \
                 started, get it with the tool {TOOL} of the MCP server {CONNECTORS}, as {}.",
                json!({"skill": its.called()})
            ))
        });
        let lines: Vec<_> = lines.collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    fn kept_from_connectors(&self) -> PathBuf {
        self.0.home.0.join("skills/served")
    }

    pub fn keeps_skills_of(&self, serving: &Serving) -> io::Result<Kept> {
        Kept::in_folder(self.kept_from_connectors().join(folder_of(serving)))
    }

    pub fn skill_held_by(&self, thread: ThreadId, its: &Given) -> Held {
        let own = self.home().files().of(thread).join(IN_ITS_FILES);
        Held::in_folder(own.join(folder_of(&its.serving)), &its.is.name)
    }

    pub(super) fn forget_served(&self) -> io::Result<()> {
        let Some(state) = self.heard_state() else {
            return Ok(());
        };
        let connectors = state.connectors.iter();
        let connectors = connectors.map(|(id, its)| Serving::connector(*id, its));
        let there = connectors.chain(crate::connectors::services(&state));
        let there: BTreeSet<_> = there.map(|its| folder_of(&its)).collect();
        let folders = match fs::read_dir(self.kept_from_connectors()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            folders => folders?,
        };
        let mut stay = vec![];
        for folder in folders {
            let folder = folder?;
            let is_there = folder
                .file_name()
                .to_str()
                .is_some_and(|it| there.contains(it));
            match is_there {
                true => stay.push(folder.path()),
                false => fs::remove_dir_all(folder.path())?,
            }
        }
        forget_unused(&stay, KEEP_UNUSED, MOST_KEPT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::skills::in_packs;
    use meh_link::shared::{AgreedSkill, Connector, For, McpServer};
    use meh_proto::id::ConnectorId;

    #[test]
    fn an_agent_sees_what_its_for_and_gets_the_rest_from_its_connector() {
        let connector = Connector {
            name: "Sentry".into(),
            server: McpServer::Http {
                url: "https://mcp.example.com".into(),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
            is_for: For::Every,
        };
        let its = Given {
            label: "sentry".into(),
            serving: Serving::connector(ConnectorId::made_at(1), &connector),
            uri: "skill://debug-issue/SKILL.md".into(),
            is: AgreedSkill {
                name: "debug-issue".into(),
                about: format!("Say \"why\": {}", "long ".repeat(400)),
                ..AgreedSkill::default()
            },
        };
        let folder = meh_testing::Folder::new();
        put_stubs(&[&its], "sentry", &sum_of(b"it"), &folder).unwrap();
        let listed = in_packs(&[folder.join("")]);
        assert_eq!(listed[0].name, "sentry:debug-issue");
        let about = &listed[0].about;
        assert!(about.starts_with("From the connector Sentry. Say \"why\": long"));
        assert!(is_a_connectors(&listed[0]));
        let sheet = fs::read_to_string(folder.join(".agents/skills/debug-issue/SKILL.md"));
        let sheet = sheet.unwrap();
        assert!(sheet.contains(r#"{"skill":"sentry:debug-issue"}"#));
        let mut lines = sheet.lines();
        let said = lines.find_map(|line| line.strip_prefix("description: "));
        let said: String = serde_json::from_str(said.unwrap()).unwrap();
        assert_eq!(said.chars().count(), LONGEST_ABOUT);
    }
}
