use super::*;
use crate::picker::{Choice, Picker};

fn from() -> SkillsFrom {
    SkillsFrom::Repository("acme/skills".into())
}

fn skill(id: &str, is: SkillIsNow, review: Option<Review>) -> SourceSkill {
    SourceSkill {
        id: id.into(),
        name: id.into(),
        is,
        sum: Some(format!("what's in {id}")),
        review,
        ..SourceSkill::default()
    }
}

fn index(takes_all: bool, skills: Vec<SourceSkill>) -> Index {
    let source = SkillSource {
        from: from(),
        name: "acme/skills".into(),
        is_trusted: false,
        takes_all,
        skills,
        has_more: false,
        review: None,
        waits_since_ms: 0,
        lacks_its_account: false,
    };
    Index {
        skill_sources: vec![source],
        ..Index::default()
    }
}

fn three(takes_all: bool) -> Index {
    let skills = vec![
        skill("lint", SkillIsNow::On, None),
        skill("ship", SkillIsNow::On, None),
        skill("test", SkillIsNow::Off, None),
    ];
    index(takes_all, skills)
}

fn after(index: &Index, picks: &[Pick]) -> (Option<SetSource>, String) {
    let was = Chosen::of(&index.skill_sources[0]);
    let mut picker = Picker::new(index, Choice::Skills(was.clone()));
    for pick in picks {
        picker.flip(index, pick);
    }
    let Some((_, Choice::Skills(now))) = picker.changed(index) else {
        return (None, was.words(index));
    };
    (now.sets(&was), now.words(index))
}

fn pick(id: &str) -> Pick {
    Pick::Skill(id.into())
}

fn yes(ids: &[&str]) -> BTreeMap<String, String> {
    let each = ids.iter();
    each.map(|id| ((*id).to_owned(), format!("what's in {id}")))
        .collect()
}

fn sets(takes_all: Option<bool>, on: &[&str], off: &[&str]) -> Option<SetSource> {
    Some(SetSource {
        from: from(),
        is_trusted: None,
        takes_all,
        yes: yes(on),
        off: off.iter().map(|id| (*id).to_owned()).collect(),
    })
}

#[test]
fn what_you_tick_is_sent_once_and_names_what_was_shown() {
    let index = three(false);
    assert_eq!(after(&index, &[]), (None, "lint, ship".into()));
    let (sent, words) = after(&index, &[pick("test"), pick("lint")]);
    assert_eq!(sent, sets(None, &["test"], &["lint"]));
    assert_eq!(words, "ship, test");
    let same = after(&index, &[pick("test"), pick("test")]);
    assert_eq!(same.0, None, "it's as it was");
}

#[test]
fn a_version_that_comes_while_its_open_isnt_approved_with_the_one_you_saw() {
    let mut index = three(false);
    let was = Chosen::of(&index.skill_sources[0]);
    let mut now = was.clone();
    now.turn(&index, "test", true);
    index.skill_sources[0].skills[2].sum = Some("newer".into());
    assert_eq!(now.sets(&was), sets(None, &["test"], &[]));
}

#[test]
fn all_and_one_you_turned_off_first_go_together() {
    let because = "its copy was lost".to_owned();
    let lost = skill("lost", SkillIsNow::On, Some(Review::Again { because }));
    for was_all in [false, true] {
        let index = index(was_all, vec![lost.clone()]);
        let (sent, words) = after(&index, &[pick("lost"), Pick::All]);
        assert_eq!(sent, sets(Some(true), &[], &["lost"]), "{was_all}");
        assert_eq!(words, "All");
    }
}

#[test]
fn turning_the_last_one_off_is_kept_too() {
    let (sent, words) = after(&three(false), &[pick("lint"), pick("ship")]);
    assert_eq!(sent, sets(None, &[], &["lint", "ship"]));
    assert_eq!(words, "None");
}

#[test]
fn all_turns_on_whats_there_and_going_back_turns_nothing_off() {
    let (sent, words) = after(&three(false), &[Pick::All]);
    assert_eq!((sent, &*words), (sets(Some(true), &["test"], &[]), "All"));
    let (sent, words) = after(&three(true), &[Pick::All]);
    assert_eq!((sent, &*words), (sets(Some(false), &[], &[]), "lint, ship"));
    let (sent, words) = after(&three(true), &[pick("lint")]);
    assert_eq!((sent, &*words), (sets(Some(false), &[], &["lint"]), "ship"));
}

#[test]
fn all_says_yes_to_nothing_that_stopped_or_changed() {
    let because = "it changed".to_owned();
    let index = index(
        false,
        vec![
            skill("again", SkillIsNow::Off, Some(Review::Again { because })),
            skill("changed", SkillIsNow::On, Some(Review::HasChanged)),
            skill("odd", SkillIsNow::CantBeUsed, None),
            skill(
                "wanted",
                SkillIsNow::Off,
                Some(Review::Wanted { since_ms: 1 }),
            ),
        ],
    );
    let (sent, _) = after(&index, &[Pick::All]);
    assert_eq!(sent, sets(Some(true), &["wanted"], &[]));
    let lines = Chosen::of(&index.skill_sources[0]).lines(&index);
    let can: Vec<_> = lines.each.iter().map(|line| line.could_be_on).collect();
    assert_eq!(can, [false, true, false, true]);
    assert_eq!(lines.each[0].says, "Needs review");
}
