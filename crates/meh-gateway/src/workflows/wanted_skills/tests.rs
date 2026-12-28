use super::*;
use meh_link::{
    api::skill_sources::{SkillSource, SourceSkill},
    shared::{Connector, McpServer, Project, ProjectScope, Skills},
};
use meh_proto::id::{ConnectorId, ProjectId, ThreadId};
use std::collections::BTreeMap;

const REFUNDS: &str = "skill://acme/billing/refunds/SKILL.md";
const ELSEWHERE: &str = "skill://elsewhere/SKILL.md";

struct Home {
    index: Index,
    project: ProjectId,
}

fn only_for(group: Option<&str>) -> Option<String> {
    group.map(str::to_owned)
}

impl Home {
    fn new() -> Self {
        let (mut index, project) = (Index::default(), ProjectId::made_at(1));
        let its = Project {
            group: only_for(Some("Work")),
            ..Project::default()
        };
        index.state.projects.insert(project, its);
        Self { index, project }
    }

    fn has_repository(&mut self, repository: &str, group: Option<&str>, names: &[&str]) {
        let skills = Skills {
            group: only_for(group),
            ..Skills::default()
        };
        self.index.state.skills.insert(repository.into(), skills);
        let its = names.iter().map(|name| (*name, *name, SkillIsNow::Off));
        self.has_skills(SkillOrigin::Repository(repository.into()), its);
    }

    fn has_skills<'a>(
        &mut self,
        from: SkillOrigin,
        skills: impl Iterator<Item = (&'a str, &'a str, SkillIsNow)>,
    ) {
        let skills = skills.map(|(id, name, is)| SourceSkill {
            id: id.to_owned(),
            name: name.to_owned(),
            is,
            ..SourceSkill::default()
        });
        self.index.skill_sources.push(SkillSource {
            name: from.to_string(),
            from,
            is_trusted: false,
            takes_all: false,
            skills: skills.collect(),
            has_more: false,
            review: None,
            waits_since_ms: 0,
            lacks_its_account: false,
        });
    }

    fn has_connector(
        &mut self,
        name: &str,
        server: McpServer,
        skills: &[(&str, SkillIsNow)],
    ) -> ToolOwner {
        let id = ConnectorId::made_at(self.index.state.connectors.len() as u64 + 1);
        let connector = Connector {
            name: name.to_owned(),
            server,
            used_in: ProjectScope::default(),
        };
        self.index.state.connectors.insert(id, connector);
        self.index.state.settle(1);
        let its = skills.iter().map(|(uri, is)| (*uri, last_part(uri), *is));
        self.has_skills(SkillOrigin::Connector(id.into()), its);
        id.into()
    }

    fn has_service(&mut self, name: &str, skills: &[(&str, SkillIsNow)]) -> ToolOwner {
        let server = McpServer::Http {
            url: format!("https://{}.example.com/mcp", pack_name(name)),
            secrets: BTreeMap::new(),
            sign_in: false,
        };
        self.has_connector(name, server, skills)
    }

    fn finds(&self, skill: &str) -> Found {
        self.finds_after_a_look(skill, false)
    }

    fn finds_after_a_look(&self, skill: &str, was_found: bool) -> Found {
        let asked = WantSkill {
            thread: ThreadId::made_at(1),
            skill: skill.to_owned(),
            was_found,
        };
        There::of(&self.index, self.project).finds(&asked)
    }

    fn wants(&self, skill: &str) -> Option<(String, SkillOrigin, String)> {
        match self.finds(skill) {
            Found::Wanted(its) => Some((its.name, its.from, its.which)),
            _ => None,
        }
    }
}

fn of(repository: &str, name: &str, skill: &str) -> Option<(String, SkillOrigin, String)> {
    let from = SkillOrigin::Repository(repository.to_owned());
    Some((name.to_owned(), from, skill.to_owned()))
}

fn names(all: &[&str]) -> Found {
    let names = all.iter().map(|name| (*name).to_owned()).collect();
    Found::Is(SkillIs::OneOf { names })
}

const NOT_THERE: Found = Found::Is(SkillIs::NotThere);

#[test]
fn each_of_two_repositories_that_look_alike_can_be_asked_for() {
    let mut home = Home::new();
    home.has_repository("acme/a-b", Some("Work"), &["ship"]);
    home.has_repository("acme/a_b", Some("Work"), &["ship"]);
    let [first, second] = ["acme-a-b:ship", "acme-a-b-2:ship"];
    assert_eq!(home.wants(first), of("acme/a-b", first, "ship"));
    assert_eq!(home.wants(second), of("acme/a_b", second, "ship"));
    assert_eq!(home.wants("acme/a_b:ship"), of("acme/a_b", second, "ship"));
    assert_eq!(home.finds("ship"), names(&[first, second]));
}

#[test]
fn only_a_whole_name_of_what_the_project_may_use_asks_the_person() {
    let mut home = Home::new();
    home.has_repository("dana/skills", Some("Work"), &["changelog", "ship"]);
    home.has_repository("sam/private", Some("Home"), &["diary"]);
    let changelog = of("dana/skills", "dana-skills:changelog", "changelog");
    assert_eq!(home.wants("dana-skills:changelog"), changelog);
    assert_eq!(home.wants("Dana/skills:changelog"), changelog);
    assert_eq!(home.finds("changelog"), names(&["dana-skills:changelog"]));
    for other in [
        "sam-private:diary",
        "sam/private:diary",
        "diary",
        "dana-skills:nope",
        "else/skills:changelog",
        "",
        ":",
    ] {
        assert_eq!(home.finds(other), NOT_THERE, "{other}");
    }
    for its in &mut home.index.skill_sources[0].skills {
        its.is = SkillIsNow::On;
    }
    assert_eq!(home.finds("dana-skills:changelog"), Found::Is(SkillIs::On));
    assert_eq!(home.finds("changelog"), NOT_THERE, "none of them is off");
}

#[test]
fn a_connectors_skill_says_how_it_stands() {
    let mut home = Home::new();
    let whose = home.has_service(
        "Acme",
        &[
            (REFUNDS, SkillIsNow::Off),
            ("skill://sorted/SKILL.md", SkillIsNow::On),
            ("skill://soon/SKILL.md", SkillIsNow::Coming),
            ("skill://live/SKILL.md", SkillIsNow::CantBeUsed),
        ],
    );
    let from = SkillOrigin::Connector(whose);
    let refunds = Some(("acme:refunds".to_owned(), from, REFUNDS.to_owned()));
    for asked in ["acme:refunds", "acme-mcp:refunds", REFUNDS] {
        assert_eq!(home.wants(asked), refunds, "{asked}");
    }
    assert_eq!(home.wants(&format!("acme:{REFUNDS}")), refunds);
    assert_eq!(home.finds("acme:sorted"), Found::Is(SkillIs::On));
    let name = "acme:soon".to_owned();
    assert_eq!(
        home.finds("acme:soon"),
        Found::Is(SkillIs::Coming {
            name,
            because: None
        })
    );
    let name = "acme:live".to_owned();
    assert_eq!(
        home.finds("acme:live"),
        Found::Is(SkillIs::CantBeUsed { name })
    );
}

#[test]
fn an_address_goes_only_to_the_connector_its_from() {
    let mut home = Home::new();
    let acme = home.has_service("Acme", &[(REFUNDS, SkillIsNow::Off)]);
    let uri = ELSEWHERE.to_owned();
    let look = Found::LookUp { whose: acme, uri };
    assert_eq!(home.finds(ELSEWHERE), look, "no other has skills");
    home.has_service("Empty", &[]);
    assert_eq!(home.finds(ELSEWHERE), look);
    home.has_service("Tracker", &[(ELSEWHERE, SkillIsNow::Off)]);
    assert!(
        home.wants(ELSEWHERE).is_some(),
        "only one is known to have it"
    );
    assert_eq!(home.finds(&format!("acme:{ELSEWHERE}")), look);
    let sources = ["acme", "tracker"].map(str::to_owned).into();
    let either = Found::Is(SkillIs::WithoutItsSource { sources });
    assert_eq!(home.finds("skill://nowhere/SKILL.md"), either);
    let long = format!("acme:skill://{}/SKILL.md", "a".repeat(LONGEST_ADDRESS));
    for other in [
        "nobody:skill://elsewhere/SKILL.md",
        "acme:skill://elsewhere/readme.md",
        "acme:skill://else where/SKILL.md",
        &long,
    ] {
        assert_eq!(home.finds(other), NOT_THERE, "{other}");
    }
}

#[test]
fn a_program_on_a_device_is_asked_there_first() {
    let mut home = Home::new();
    let server = McpServer::Command {
        command: "notes".into(),
        args: vec![],
        secrets: vec![],
    };
    let whose = home.has_connector("Notes", server, &[]);
    let asked = format!("notes:{ELSEWHERE}");
    let Found::Is(SkillIs::LookThere { connector, uri, .. }) = home.finds(&asked) else {
        panic!("the device has to look");
    };
    assert_eq!((&*connector, &*uri), ("Notes", ELSEWHERE));
    let Found::Wanted(its) = home.finds_after_a_look(&asked, true) else {
        panic!("the device found it");
    };
    let from = SkillOrigin::Connector(whose);
    assert_eq!((&*its.name, its.from), ("notes:elsewhere", from));
}

#[test]
fn a_private_repository_without_its_account_says_so_whatever_is_on() {
    let mut home = Home::new();
    let its = [
        ("ship", "ship", SkillIsNow::On),
        ("test", "test", SkillIsNow::Off),
    ];
    home.has_repository("acme/skills", None, &[]);
    home.index.skill_sources.clear();
    let from = SkillOrigin::Repository("acme/skills".into());
    home.has_skills(from, its.into_iter());
    assert_eq!(home.finds("acme-skills:ship"), Found::Is(SkillIs::On));
    home.index.skill_sources[0].lacks_its_account = true;
    let why = NO_ACCOUNT.to_owned();
    let out_of_reach = Found::Is(SkillIs::OutOfReach { why });
    for asked in ["acme-skills:ship", "acme/skills:test"] {
        assert_eq!(home.finds(asked), out_of_reach, "{asked}");
    }
    assert_eq!(home.finds("test"), NOT_THERE);
}

#[test]
fn a_connector_thats_signed_out_wants_a_sign_in_and_names_none_of_its_skills() {
    let mut home = Home::new();
    let skills = [
        (REFUNDS, SkillIsNow::Off),
        ("skill://sorted/SKILL.md", SkillIsNow::On),
        ("skill://soon/SKILL.md", SkillIsNow::Coming),
    ];
    let acme = home.has_service("Acme", &skills);
    let id = acme.connector().unwrap();
    let its = home.index.state.connectors.get_mut(&id).unwrap();
    if let McpServer::Http { sign_in, .. } = &mut its.server {
        *sign_in = true;
    }
    let connector = "Acme".to_owned();
    let wants_one = Found::Is(SkillIs::SignedOut { connector });
    for asked in [
        "acme:refunds",
        "acme:sorted",
        "acme:soon",
        "acme:nope",
        "acme-mcp:refunds",
        "acme:skill://acme/billing/refunds/SKILL.md",
    ] {
        assert_eq!(home.finds(asked), wants_one, "{asked}");
    }
    for asked in ["refunds", REFUNDS, "other:refunds"] {
        assert_eq!(home.finds(asked), NOT_THERE, "{asked}");
    }
    home.index.sign_ins.insert(id, Default::default());
    assert!(home.wants("acme:refunds").is_some());
}

#[test]
fn a_name_never_leads_to_another_connector_thats_called_almost_the_same() {
    let mut home = Home::new();
    let acme = home.has_service("Acme", &[(REFUNDS, SkillIsNow::On)]);
    home.has_service("Acme MCP", &[(REFUNDS, SkillIsNow::Off)]);
    let its = home
        .index
        .state
        .connectors
        .get_mut(&acme.connector().unwrap());
    if let McpServer::Http { sign_in, .. } = &mut its.unwrap().server {
        *sign_in = true;
    }
    let connector = "Acme".to_owned();
    let wants_one = Found::Is(SkillIs::SignedOut { connector });
    assert_eq!(home.finds("acme:refunds"), wants_one);
    assert!(home.wants("acme-mcp:refunds").is_some());
    home.index
        .sign_ins
        .insert(acme.connector().unwrap(), Default::default());
    home.index.skill_sources.remove(0);
    assert_eq!(home.finds("acme:refunds"), NOT_THERE, "it has none now");
}
