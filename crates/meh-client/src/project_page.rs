use crate::{
    board::Board,
    connectors::{self, InAProject, Offer, Row},
    extensions::icon_of,
    known::{Seen, Slot, Version},
    servers, skills,
    words::{all, count},
};
use meh_link::{
    api::{
        Index,
        connectors::OfferFrom,
        guide::{GetProjectGuide, ProjectGuide},
    },
    shared::{For, Whose},
};
use meh_proto::{
    extension::ExtensionId,
    id::{ProjectId, ThreadId},
};
use std::collections::BTreeSet;

pub const NO_INSTRUCTIONS: &str = "No AGENTS.md yet";
pub const WITHOUT_INSTRUCTIONS: &str = "Agents start without knowing how things work here";
const MOST_NAMED: usize = 3;
const IN_SKILLS: &str = "Skills";
const IN_CONNECTORS: &str = "Connectors";
const IN_EXTENSIONS: &str = "Extensions";

impl Board {
    pub fn looks_at_project(&mut self, project: ProjectId) {
        self.asks_again(&Slot::of(&GetProjectGuide { project }));
        self.looks_for_offers(&For::Project(project));
        self.wants_project(project);
    }

    pub fn wants_project(&mut self, project: ProjectId) {
        self.wants(GetProjectGuide { project }, Version::newest());
        self.wants_offers(&For::Project(project));
    }

    pub fn project_guide(&self, project: ProjectId) -> Seen<ProjectGuide> {
        self.seen(&Slot::of(&GetProjectGuide { project }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupFailed {
    pub on: String,
    pub said_in: Option<(ThreadId, u64)>,
    pub script: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeadsTo {
    Skills(skills::Id),
    Whose(Whose),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    Of(&'static str),
    Extension(String),
    Site(Option<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct From {
    pub leads_to: LeadsTo,
    pub icon: Icon,
    pub name: String,
    pub about: String,
    pub kept_in: &'static str,
    is_for_every: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shared {
    pub title: String,
    pub about: String,
    pub all: Vec<From>,
}

pub fn setup_failed(index: &Index, project: ProjectId) -> Option<SetupFailed> {
    let script = index.state.projects.get(&project)?.setup.script.clone()?;
    let its = index.workers.iter().filter_map(|(device, info)| {
        let failed = info.projects.setups_failed.get(&project)?;
        (failed.script == script).then_some((*device, failed))
    });
    let its: Vec<_> = its.collect();
    let (_, last) = its.iter().max_by_key(|(_, failed)| failed.at_ms)?;
    let on = its.iter();
    let on = on.map(|(device, _)| index.state.device_name(*device));
    let mut on: Vec<_> = on.collect();
    on.sort();
    let on = match on.len() {
        many if many > MOST_NAMED => count(many as u64, "device"),
        _ => all(&on),
    };
    Some(SetupFailed {
        on: format!("On {on}"),
        said_in: Some((last.thread, last.seq)).filter(|(it, _)| index.threads.contains_key(it)),
        script,
    })
}

pub fn own_connectors(index: &Index, project: ProjectId) -> Vec<InAProject> {
    connectors::differing_in(index, project)
}

pub fn sign_in_problems(index: &Index, project: ProjectId) -> Vec<(Whose, String)> {
    let on = own_connectors(index, project)
        .into_iter()
        .filter(|it| it.is_on);
    let rows = on.filter_map(|it| connectors::row_of(index, it.whose));
    rows.filter_map(|row| Some((row.id, sign_in_problem(&row)?)))
        .collect()
}

fn sign_in_problem(row: &Row) -> Option<String> {
    let why = row.wants_sign_in.filter(|_| row.waits_for_a_sign_in())?;
    Some(match why {
        connectors::EXPIRED => format!("{}'s sign-in expired", row.name),
        _ => format!("{} needs a sign-in", row.name),
    })
}

pub fn not_added(offers: Vec<Offer>, of: ProjectId) -> Vec<(Offer, String)> {
    let its = offers.into_iter().filter_map(|offer| match &offer.is.from {
        OfferFrom::Repository { file, project, .. } if *project == Some(of) => {
            let file = servers::readable(file);
            Some((offer, file))
        }
        _ => None,
    });
    its.collect()
}

pub fn shared_connectors(index: &Index, project: ProjectId) -> Shared {
    let its = index.state.projects.get(&project);
    let ids = its.into_iter().flat_map(|its| &its.connectors);
    let connectors = ids.filter_map(|id| {
        let connector = index.state.connectors.get(id)?;
        if connector.used_in.differs_in(project) {
            return None;
        }
        let row = connectors::row_of(index, (*id).into())?;
        Some(From {
            leads_to: LeadsTo::Whose(row.id),
            icon: Icon::Site(row.site),
            name: row.name,
            about: row.host.unwrap_or_default(),
            kept_in: IN_CONNECTORS,
            is_for_every: connector.used_in.group.is_none(),
        })
    });
    let extensions = extensions(index, project);
    let extensions = extensions.map(|id| from_extension(index, id, String::new()));
    shared(index, project, connectors.chain(extensions).collect())
}

pub fn shared_skills(index: &Index, project: ProjectId) -> Shared {
    let picked: BTreeSet<_> = index.state.skills_for(project).map(|(it, _)| it).collect();
    let repositories = skills::repositories(index).into_iter();
    let repositories = repositories.filter(|it| picked.contains(&*it.repository));
    let repositories = repositories.map(|it| {
        let on = it.skills.iter().filter(|skill| skill.is_on).count();
        From {
            leads_to: LeadsTo::Skills(it.id),
            icon: Icon::Of("book-open"),
            name: it.name,
            about: match on {
                0 => String::new(),
                on => count(on as u64, "skill"),
            },
            kept_in: IN_SKILLS,
            is_for_every: it.group.is_none(),
        }
    });
    let connectors = index.state.projects.get(&project);
    let connectors = connectors.into_iter().flat_map(|its| &its.connectors);
    let connectors = connectors.filter_map(|id| {
        let used_in = &index.state.connectors.get(id)?.used_in;
        if used_in.differs_in(project) {
            return None;
        }
        let row = connectors::row_of(index, (*id).into())?;
        let about = its_skills(&row)?;
        Some(From {
            leads_to: LeadsTo::Whose(row.id),
            icon: Icon::Site(row.site),
            name: row.name,
            about,
            kept_in: IN_CONNECTORS,
            is_for_every: used_in.group.is_none(),
        })
    });
    let extensions = extensions(index, project).filter_map(|id| {
        let about = its_skills(&connectors::row_of(index, id.into())?)?;
        Some(from_extension(index, id, about))
    });
    let all = repositories.chain(connectors).chain(extensions);
    shared(index, project, all.collect())
}

fn its_skills(row: &Row) -> Option<String> {
    let on = row.skills.all.iter().filter(|skill| skill.is_on);
    let names: Vec<_> = on.map(|skill| skill.is.name.as_str()).collect();
    match names.len() {
        0 => None,
        1 | 2 => Some(names.join(", ")),
        many => Some(count(many as u64, "skill")),
    }
}

fn extensions(index: &Index, project: ProjectId) -> impl Iterator<Item = ExtensionId> {
    let kept = index.state.extensions.iter();
    let on =
        kept.filter(move |(id, _)| index.state.has_on(id) && index.state.has_tools_of(project, id));
    on.filter_map(move |(id, kept)| {
        let id: ExtensionId = id.parse().ok()?;
        let has_its_account = !kept.needs_its_account() || index.state.is_signed_in(id);
        let brings_tools = kept.has_program || kept.service.is_some() && has_its_account;
        let used_in = index.state.used_in(id.into());
        let is_as_usual = used_in.is_none_or(|its| !its.differs_in(project));
        (brings_tools && is_as_usual).then_some(id)
    })
}

fn from_extension(index: &Index, id: ExtensionId, about: String) -> From {
    From {
        leads_to: LeadsTo::Whose(id.into()),
        icon: Icon::Extension(icon_of(&index.state, id)),
        name: index.state.extension_name(id.as_str()),
        about,
        kept_in: IN_EXTENSIONS,
        is_for_every: true,
    }
}

fn shared(index: &Index, project: ProjectId, mut all: Vec<From>) -> Shared {
    all.sort_by_key(|from| from.name.to_lowercase());
    let group = index.state.projects.get(&project);
    let group = group.and_then(|its| its.group.clone()).unwrap_or_default();
    let is_every = all.iter().any(|from| from.is_for_every);
    let is_group = all.iter().any(|from| !from.is_for_every);
    let names: Vec<_> = all.iter().map(|from| from.name.as_str()).collect();
    Shared {
        title: match (is_group, is_every) {
            (true, true) => format!("In {group} and every project"),
            (true, false) => format!("In {group}"),
            (false, _) => "In every project".to_owned(),
        },
        about: names.join(", "),
        all,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{KnownSkill, KnownSkills, projects::FailedSetup, settings::Change},
        shared::{Connector, McpServer, Project, Skills, Within},
    };
    use meh_proto::{
        id::{ConnectorId, DeviceId},
        skills::Picked,
    };
    use std::collections::BTreeMap;

    fn index() -> (Index, ProjectId) {
        let (mut index, here) = (Index::default(), ProjectId::made_at(1));
        let mut project = Project {
            group: Some("Work".into()),
            ..Project::default()
        };
        let all = [
            ("Linear", For::Project(here)),
            ("Notion", For::Group("Work".into())),
            ("Figma", For::Every),
        ];
        for (at, (name, is_for)) in all.into_iter().enumerate() {
            let id = ConnectorId::made_at(at as u64 + 1);
            let server = McpServer::Http {
                url: format!("https://{}.example/mcp", name.to_lowercase()),
                secrets: BTreeMap::new(),
                sign_in: name == "Linear",
            };
            let connector = Connector {
                name: name.into(),
                server,
                used_in: is_for.into(),
            };
            index.state.connectors.insert(id, connector);
            project.connectors.insert(id);
        }
        index.state.projects.insert(here, project);
        (index, here)
    }

    #[test]
    fn whats_only_here_is_apart_from_what_other_projects_have() {
        let (index, here) = index();
        let own = own_connectors(&index, here);
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].name, "Linear");
        let shared = shared_connectors(&index, here);
        assert_eq!(shared.title, "In Work and every project");
        assert_eq!(shared.about, "Figma, Notion");
        assert!(shared.all.iter().all(|it| it.kept_in == IN_CONNECTORS));
    }

    #[test]
    fn whats_turned_off_here_is_listed_apart_and_needs_no_sign_in() {
        let (mut index, here) = index();
        let connectors = index.state.connectors.iter();
        let ids: BTreeMap<_, _> = connectors.map(|(id, it)| (it.name.clone(), *id)).collect();
        let mut turn = |name: &str, on| {
            let (whose, within) = (ids[name].into(), Within::Project(here));
            index
                .state
                .show(&Change::UsedIn { whose, within, on }, 1)
                .unwrap();
            let own = own_connectors(&index, here).into_iter();
            let own: Vec<_> = own.map(|it| (it.name, it.is_on)).collect();
            let problems = sign_in_problems(&index, here).len();
            (own, shared_connectors(&index, here).about, problems)
        };
        let listed = |its: &[(&str, bool)]| -> Vec<_> {
            its.iter()
                .map(|(name, on)| ((*name).to_owned(), *on))
                .collect()
        };
        let (own, shared, _) = turn("Figma", false);
        assert_eq!(own, listed(&[("Figma", false), ("Linear", true)]));
        assert_eq!(shared, "Notion");
        let (own, shared, _) = turn("Figma", true);
        assert_eq!(own, listed(&[("Linear", true)]));
        assert_eq!(shared, "Figma, Notion");
        let (own, _, problems) = turn("Linear", false);
        assert_eq!((own, problems), (vec![], 0));
    }

    #[test]
    fn a_repository_of_skills_says_how_many_are_on() {
        let (mut index, here) = index();
        let skills = Skills {
            picked: Picked::All,
            ..Skills::default()
        };
        index.state.skills.insert("acme/pstack".into(), skills);
        let known = |name: &str| KnownSkill {
            name: name.into(),
            ..KnownSkill::default()
        };
        let known = KnownSkills {
            skills: vec![known("how"), known("why")],
            ..KnownSkills::default()
        };
        index.skills.insert("acme/pstack".into(), known);
        let shared = shared_skills(&index, here);
        assert_eq!(shared.title, "In every project");
        let its = &shared.all[0];
        assert_eq!((&*its.name, &*its.about), ("acme/pstack", "2 skills"));
        assert!(shared_skills(&index, ProjectId::made_at(9)).all.is_empty());
    }

    #[test]
    fn a_failed_setup_says_where_until_the_script_goes() {
        let (mut index, here) = index();
        let thread = ThreadId::made_at(1);
        for (at, at_ms) in [(1, 5), (2, 9)] {
            let failed = FailedSetup {
                thread,
                at_ms,
                seq: 3,
                script: "npm ci".into(),
            };
            let info = index.workers.entry(DeviceId::made_at(at)).or_default();
            info.projects.setups_failed.insert(here, failed);
        }
        assert_eq!(setup_failed(&index, here), None);
        let its = index.state.projects.get_mut(&here).unwrap();
        its.setup.script = Some("npm run setup".into());
        assert_eq!(setup_failed(&index, here), None, "it's another script now");
        let its = index.state.projects.get_mut(&here).unwrap();
        its.setup.script = Some("npm ci".into());
        let failed = setup_failed(&index, here).unwrap();
        assert!(failed.on.starts_with("On ") && failed.on.contains(" and "));
        assert_eq!((failed.said_in, &*failed.script), (None, "npm ci"));
        let its = index.workers.values().next().unwrap().clone();
        for at in 3..5 {
            index.workers.insert(DeviceId::made_at(at), its.clone());
        }
        assert_eq!(setup_failed(&index, here).unwrap().on, "On 4 devices");
    }
}
