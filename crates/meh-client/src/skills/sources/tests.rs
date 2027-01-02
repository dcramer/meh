use super::*;
use meh_link::{
    api::background_jobs::{JobKey, JobKind, JobStatus},
    shared::{Connector, McpServer, ProjectScope, Skills},
};
use meh_proto::id::ConnectorId;

const REPOSITORY: &str = "acme/skills";
const LINEAR: &str = "0000000005000000000000000Z";

fn repository() -> SkillOrigin {
    SkillOrigin::Repository(REPOSITORY.into())
}

fn its_id() -> ConnectorId {
    LINEAR.parse().unwrap()
}

fn linear() -> SkillOrigin {
    SkillOrigin::Connector(its_id().into())
}

fn skill(name: &str, is: SkillIsNow, review: Option<Review>) -> SourceSkill {
    SourceSkill {
        id: name.into(),
        name: name.into(),
        is,
        sum: Some(format!("what's in {name}")),
        review,
        ..SourceSkill::default()
    }
}

fn of(from: SkillOrigin, name: &str, skills: Vec<SourceSkill>) -> SkillSource {
    let needs = skills.iter().filter(|skill| skill.review.is_some());
    let review = skills.first().and_then(|first| {
        Some(ToReview {
            is: first.review.clone()?,
            first: first.id.clone(),
            count: needs.count() as u64,
        })
    });
    SkillSource {
        from,
        name: name.into(),
        is_trusted: false,
        takes_all: false,
        skills,
        has_more: false,
        review,
        waits_since_ms: 0,
        lacks_its_account: false,
    }
}

fn index(sources: Vec<SkillSource>) -> Index {
    let mut index = Index {
        skill_sources: sources,
        ..Index::default()
    };
    let linear = Connector {
        name: "Linear".into(),
        server: McpServer::Http {
            url: "https://mcp.linear.app/mcp".into(),
            secrets: [].into(),
            sign_in: false,
        },
        used_in: ProjectScope::default(),
    };
    let state = &mut index.state;
    state.connectors.insert(its_id(), linear);
    state.skills.insert(REPOSITORY.into(), Skills::default());
    index
}

fn looks(index: &mut Index, doing: JobStatus) {
    let key = JobKey::new(JobKind::Skills, REPOSITORY);
    index.work.insert(key, doing);
}

#[test]
fn sources_are_shown_as_the_gateway_lists_them() {
    let off = skill("plan", SkillIsNow::Off, None);
    let on = |name: &str| skill(name, SkillIsNow::On, None);
    let index = index(vec![
        of(linear(), "Linear", vec![off.clone(), on("triage")]),
        of(repository(), "Acme/skills", vec![on("ship")]),
    ]);
    let all = sources(&index);
    let said = all.iter().map(|its| (&*its.is.name, its.how_many()));
    let said: Vec<_> = said.collect();
    let is = [
        ("Linear", "1 of 2".into()),
        ("Acme/skills", "1 of 1".into()),
    ];
    assert_eq!(said, is);
    assert_eq!(all[0].names(), "triage, plan", "what's on comes first");
    for its in &all {
        assert_eq!(marked(&index, its.source_mark()).as_ref(), Some(its));
        assert_eq!(source(&index, &its.is.from).as_ref(), Some(its));
    }
    let page = "https://github.com/Acme/skills";
    assert_eq!(all[1].page().as_deref(), Some(page));
    assert_eq!(all[0].page(), None);
}

#[test]
fn one_you_just_added_or_removed_shows_so_at_once() {
    let mut index = index(vec![]);
    let its = source(&index, &repository()).unwrap();
    assert!(its.is_reading);
    assert_eq!((&*its.is.name, its.state()), (REPOSITORY, None));
    let ship = skill("ship", SkillIsNow::On, None);
    index.skill_sources = vec![of(repository(), "Acme/skills", vec![ship])];
    assert_eq!(sources(&index).len(), 1);
    index.state.skills.clear();
    assert!(sources(&index).is_empty());
}

#[test]
fn a_private_repository_without_its_account_says_so_before_the_next_look() {
    let ship = skill("ship", SkillIsNow::On, None);
    let mut its = of(repository(), "Acme/skills", vec![ship]);
    its.lacks_its_account = true;
    let its = source(&index(vec![its]), &repository()).unwrap();
    assert_eq!(its.state(), Some(sentence(NO_ACCOUNT)));
}

#[test]
fn a_repository_says_what_came_of_the_last_look() {
    const MINUTE: u64 = 60_000;
    let mut index = index(vec![]);
    let doing = JobStatus {
        since_ms: Some(9),
        is_asked: true,
        last_ms: Some(5 * MINUTE),
        trouble: Some("couldn't reach GitHub".into()),
        again_ms: None,
    };
    looks(&mut index, doing.clone());
    let its = source(&index, &repository()).unwrap();
    assert!(its.is_checking && !its.is_reading);
    assert_eq!(its.state().as_deref(), Some("Couldn't reach GitHub."));
    let checked = last_checked(&sources(&index), 9 * MINUTE);
    assert_eq!(checked.as_deref(), Some("Checked 4 minutes ago"));
    let by_itself = JobStatus {
        is_asked: false,
        trouble: None,
        ..doing
    };
    looks(&mut index, by_itself);
    let its = source(&index, &repository()).unwrap();
    assert!(!its.is_checking, "by itself it does so unseen");
    assert_eq!(its.state().as_deref(), Some("Up to date"));
}

#[test]
fn why_it_needs_you_is_said_in_the_list_and_in_the_bell() {
    let because = || "it changed".to_owned();
    let again = || Review::Again { because: because() };
    let wanted = || Review::Wanted { since_ms: 1 };
    let (on, off) = (SkillIsNow::On, SkillIsNow::Off);
    for (is, review, one, several, bell) in [
        (
            off,
            again(),
            "ship isn't turned on: it changed",
            "2 skills need another review",
            "ship from Linear needs another review",
        ),
        (
            on,
            again(),
            "ship couldn't be updated: it changed",
            "2 skills need another review",
            "ship from Linear needs another review",
        ),
        (
            off,
            wanted(),
            "An agent requested ship",
            "Agents requested 2 skills",
            "An agent requested ship from Linear",
        ),
        (
            on,
            Review::HasChanged,
            "ship has a new version. The current version is still on",
            "2 skills have new versions. The current versions are still on",
            "ship from Linear has a new version",
        ),
        (
            off,
            Review::IsNew,
            "ship is new and not turned on",
            "2 skills are new and not turned on",
            "ship from Linear is new",
        ),
    ] {
        let ship = skill("ship", is, Some(review.clone()));
        let just_one = index(vec![of(linear(), "Linear", vec![ship.clone()])]);
        let its = source(&just_one, &linear()).unwrap();
        assert_eq!(its.why().as_deref(), Some(one));
        assert_eq!(its.in_the_bell().as_deref(), Some(bell));
        assert_eq!(its.first(), Some(its.which("ship")));
        assert!(says(&its.is.skills[0]).is_some());
        let both = vec![ship, skill("test", is, Some(review))];
        let both = index(vec![of(linear(), "Linear", both)]);
        let its = source(&both, &linear()).unwrap();
        assert_eq!(its.why().as_deref(), Some(several));
    }
}

#[test]
fn a_switch_says_yes_to_exactly_what_was_listed() {
    let unread = SourceSkill {
        sum: None,
        ..skill("test", SkillIsNow::CantBeUsed, None)
    };
    let ship = skill("ship", SkillIsNow::Off, None);
    let index = index(vec![of(linear(), "Linear", vec![ship, unread])]);
    let its = source(&index, &linear()).unwrap();
    let on = its.turns("ship", true).unwrap();
    assert_eq!(on.yes["ship"], "what's in ship");
    assert!(on.off.is_empty());
    let off = its.turns("ship", false).unwrap();
    assert!(off.yes.is_empty() && off.off.contains("ship"));
    assert_eq!(its.turns("test", true), None);
    assert_eq!(its.turns("gone", false), None);
}

#[test]
fn a_skill_says_what_its_doing() {
    let on = skill("ship", SkillIsNow::On, None);
    assert_eq!(says(&on), None);
    let updating = SourceSkill {
        is_updating: true,
        ..on.clone()
    };
    let gone = SourceSkill {
        is_gone: true,
        ..on
    };
    let coming = skill("ship", SkillIsNow::Coming, None);
    let held_up = |its: &SourceSkill| SourceSkill {
        held_up_by: Some("it's off".into()),
        ..its.clone()
    };
    for (skill, words) in [
        (held_up(&coming), "Waiting: it's off"),
        (held_up(&updating), "Update pending: it's off"),
        (updating, "Downloading update"),
        (gone, "Removed from the source. Your copy is still on"),
        (coming, "Downloading"),
    ] {
        assert_eq!(says(&skill).as_deref(), Some(words));
    }
}
