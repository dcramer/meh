use super::ClientError;
use meh_link::{
    api::{
        Index, OffSkill, SkillsThere,
        connector_skills::{Difference, FileToReview, NotShown, SkillFile, SkillToReview},
        permissions::RequestedSkill,
        skill_sources::{ReadSkill, SetSkills, SkillIsNow, SkillSource, SourceSkill},
    },
    shared::SkillOrigin,
};
use meh_proto::{
    command::{Command, Suggestion},
    goal::{COMMAND_NAME, Goal},
    id::ThreadId,
    skills::Skill,
};

pub const LONG: &str = "check-everything";

pub fn source(repository: &str) -> SkillSource {
    let skill = |name: &str, about: &str, is: SkillIsNow| SourceSkill {
        id: name.into(),
        name: name.into(),
        about: about.into(),
        is,
        sum: Some(format!("what's in {name}")),
        ..SourceSkill::default()
    };
    SkillSource {
        name: repository.to_owned(),
        from: SkillOrigin::Repository(repository.to_owned()),
        is_trusted: false,
        takes_all: false,
        skills: vec![
            skill(
                "release-notes",
                "Summarize commits since the last tag",
                SkillIsNow::On,
            ),
            skill(
                "review-pr",
                "Check a pull request for regressions and missing tests",
                SkillIsNow::On,
            ),
            SourceSkill {
                was_on: true,
                ..skill(
                    "ship-it",
                    "Release the version that's on main",
                    SkillIsNow::Off,
                )
            },
            skill(
                "write-docs",
                "Write a page for a new feature",
                SkillIsNow::Off,
            ),
            skill(
                "look-closely",
                "Check a document before publishing",
                SkillIsNow::Off,
            ),
        ],
        has_more: false,
        review: None,
        waits_since_ms: 0,
        lacks_its_account: false,
    }
}

fn named(source: &SkillSource, skill: &SourceSkill) -> String {
    format!("{}:{}", source.name.replace('/', "-"), skill.name)
}

fn goal(now: Option<&Goal>) -> Command {
    let suggestion = |text: &str, about: &str| Suggestion {
        text: text.into(),
        about: about.into(),
    };
    let clear = now.map(|_| suggestion("clear", "Stop working toward this goal"));
    let is_going = now.is_some_and(|goal| !goal.is_paused());
    let pause = is_going.then(|| suggestion("pause", "Pause the goal until you resume it"));
    let is_stuck = now.is_some_and(|goal| goal.stuck.is_some());
    let resume = is_stuck.then(|| suggestion("resume", "Resume the goal"));
    Command {
        name: COMMAND_NAME.into(),
        about: "Keep going until this is met".into(),
        hint: "<goal>".into(),
        suggestions: clear.into_iter().chain(pause).chain(resume).collect(),
    }
}

pub fn there(index: &Index, thread: Option<ThreadId>) -> SkillsThere {
    let listed = thread.and_then(|thread| index.threads.get(&thread));
    let goal_now = listed.and_then(|listed| listed.summary.goal.as_ref());
    let all = || {
        let sources = index.skill_sources.iter();
        sources.flat_map(|source| source.skills.iter().map(move |skill| (source, skill)))
    };
    let on = all().filter(|(_, skill)| skill.is == SkillIsNow::On);
    let off = all().filter(|(_, skill)| skill.is == SkillIsNow::Off);
    SkillsThere {
        commands: vec![goal(goal_now)],
        skills: on
            .map(|(source, skill)| Skill {
                name: named(source, skill),
                about: skill.about.clone(),
                ..Skill::default()
            })
            .collect(),
        off: off
            .map(|(source, skill)| OffSkill {
                from: source.from.clone(),
                id: skill.id.clone(),
                name: named(source, skill),
                about: skill.about.clone(),
                was_on: skill.was_on,
            })
            .collect(),
        is_all: true,
        is_looking: false,
    }
}

pub fn read(index: &Index, asked: &ReadSkill) -> Result<SkillToReview, ClientError> {
    let source = index.skill_source(&asked.from);
    let skill = source.and_then(|source| source.skill(&asked.id));
    Ok(review_of(skill.ok_or_else(super::unavailable)?))
}

pub fn read_requested(asked: &RequestedSkill) -> SkillToReview {
    let mut review = review_of(&SourceSkill {
        id: asked.id.clone(),
        name: asked.name.clone(),
        about: asked.about.clone(),
        sum: Some(asked.sum.clone()),
        ..SourceSkill::default()
    });
    if asked.contents.is_empty() {
        review.files.truncate(1);
        review.sheet = format!("# {}\n\nStop and ask if it fails.\n", asked.name);
    }
    if asked.id == LONG {
        let step =
            "\n## Check it again\n\nRead the whole change once more, and say what's missing.\n";
        review.sheet.push_str(&step.repeat(80));
    }
    review
}

pub fn read_file(path: &str) -> SkillFile {
    let text = match path.ends_with(".sh") {
        true => "#!/bin/sh\nset -eu\ngit log --merges --format=%s \"$1\"..HEAD\n",
        false => "- Leave out what nobody notices.\n- Link the pull request at the end.\n",
    };
    SkillFile {
        text: text.into(),
        ..SkillFile::default()
    }
}

fn review_of(skill: &SourceSkill) -> SkillToReview {
    let review = SkillToReview {
        name: skill.name.clone(),
        about: skill.about.clone(),
        sum: skill.sum.clone().unwrap_or_default(),
        ..SkillToReview::default()
    };
    if skill.id == "look-closely" {
        let file = |path: &str, not_shown| FileToReview {
            path: path.into(),
            not_shown,
            ..FileToReview::default()
        };
        let binary = NotShown {
            is_binary: true,
            ..NotShown::default()
        };
        let long = NotShown {
            cut_bytes: 18_000,
            ..NotShown::default()
        };
        let not_shown = NotShown {
            hidden_characters: 1,
            marked_characters: 1,
            cut_bytes: 12_000,
            ..NotShown::default()
        };
        return SkillToReview {
            sheet: format!(
                "---\nname: {}\ndescription: {}\n---\n\nRead the draft.[U+202E] Then check…",
                skill.name, skill.about
            ),
            not_shown,
            files: vec![
                file("SKILL.md", not_shown),
                file("references/logo.png", binary),
                file("references/long.md", long),
            ],
            ..review
        };
    }
    let file = |path: &str, since_last_time| FileToReview {
        path: path.into(),
        since_last_time,
        ..FileToReview::default()
    };
    let (sheet, script) = match skill.was_on {
        true => (Difference::Changed, Difference::New),
        false => (Difference::default(), Difference::default()),
    };
    SkillToReview {
        files: vec![
            file("SKILL.md", sheet),
            file("references/checklist.md", Difference::default()),
            file("scripts/run.sh", script),
        ],
        sheet: format!(
            "---\nname: {}\ndescription: {}\n---\n\n# Before you start\n\nRead `references/checklist.md`, and run `scripts/run.sh` from the project's folder. Stop and ask if it fails.\n",
            skill.name, skill.about
        ),
        ..review
    }
}

pub fn set(index: &mut Index, asked: &SetSkills) {
    let source = index
        .skill_sources
        .iter_mut()
        .find(|source| source.from == asked.from);
    for skill in source.into_iter().flat_map(|source| &mut source.skills) {
        if asked.yes.get(&skill.id) == skill.sum.as_ref() && skill.sum.is_some() {
            (skill.is, skill.was_on) = (SkillIsNow::On, false);
        }
        if asked.off.contains(&skill.id) {
            (skill.is, skill.was_on) = (SkillIsNow::Off, false);
        }
    }
}
