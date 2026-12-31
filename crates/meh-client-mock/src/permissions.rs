use super::{LATER, Mock, Pacing, World, automations, fixtures::ThreadLog, parse, reply, skills};
use meh_client::link::{Told, unavailable};
use meh_link::{
    api::{
        Endpoint as _, ErrorCode, News,
        automations::AutomationQuestion,
        permissions::{
            ApprovalAnswer, ApprovePermission, Asked, Asker, ChangedPermission, DeclinePermission,
            FORMAT, GetPermission, Line, PermissionQuestion, PermissionRequest, PermissionState,
            Question, QuestionTone, ReadRequestedSkill, ReadRequestedSkillFile, RequestedSkill,
            Source,
        },
    },
    client::ClientError,
};
use meh_proto::{
    content::Block,
    event::{EventKind, NotePermission, PermissionEnd, TurnEnd, Usage},
    id::{ArtifactId, DeviceId, MessageId, PermissionId, ThreadId},
    profile::Harness,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MINUTE: u64 = 60_000;
const CHANGED: &str = "It isn't the same as when you opened this, so nothing was done.";
const TOO_OLD_TO_SHOW: &str = "this app can't show all of it. Update meh to answer";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Goes {
    Well,
    Changes,
    Stays,
    Away,
    Ended(PermissionEnd, &'static str),
}

#[derive(Clone, Copy)]
enum AsksFor {
    Extension,
    Skills(&'static [&'static [&'static str]]),
    Automation,
    Tool {
        tone: QuestionTone,
        badge_icon: &'static str,
        button: &'static str,
        with_state: bool,
    },
}

pub(super) struct Asks {
    request: PermissionRequest,
    question: PermissionQuestion,
    asks_for: AsksFor,
    goes: Goes,
    fails_to_read: bool,
}

pub(super) type Permissions = BTreeMap<PermissionId, Asks>;

struct Sample {
    title: &'static str,
    name: &'static str,
    asks_for: AsksFor,
    goes: Goes,
    change: fn(&mut PermissionRequest, &mut PermissionQuestion),
}

const REPOSITORY: &str = "acme/skills";
const UNREADABLE: &str = "draw-charts";
const SKILLS: [(&str, &str, &str); 22] = [
    (
        "release-notes",
        "Writes release notes from what was merged since the last tag.",
        "3 files, 1 script",
    ),
    ("changelog", "Keeps CHANGELOG.md up to date.", ""),
    (
        "triage",
        "Sorts new issues, and finds those that were reported before.",
        "3 files, 1 script",
    ),
    (
        "db-migrate",
        "Writes and checks a database migration.",
        "3 files, 1 script",
    ),
    (
        skills::LONG,
        "Goes through a change from the first line to the last, compares it with what was asked for, looks for what nobody mentioned, and only then says whether it can be merged, with a reason for each thing it found on the way.",
        "3 files, 1 script",
    ),
    (
        "look-closely",
        "Checks a document before publishing.",
        "3 files",
    ),
    (
        UNREADABLE,
        "Draws a chart from a table.",
        "3 files, 1 script",
    ),
    (
        "review-pr",
        "Checks a pull request for regressions and missing tests.",
        "",
    ),
    (
        "write-docs",
        "Writes a page for a new feature.",
        "3 files, 1 script",
    ),
    (
        "ship-it",
        "Releases the version that's on main.",
        "3 files, 1 script",
    ),
    ("name-things", "Finds names that an engineer can guess.", ""),
    (
        "find-duplicates",
        "Finds code that does the same thing twice.",
        "",
    ),
    (
        "profile-page",
        "Finds out why a page is slow.",
        "3 files, 1 script",
    ),
    (
        "translate",
        "Translates the app's words and checks their length.",
        "",
    ),
    (
        "screenshots",
        "Takes a picture of every screen, light and dark.",
        "3 files, 1 script",
    ),
    (
        "fix-flaky",
        "Finds the cause of a test that fails now and then.",
        "",
    ),
    (
        "bump-packages",
        "Updates packages one by one, with their notes.",
        "3 files, 1 script",
    ),
    (
        "check-links",
        "Finds links in the docs that lead nowhere.",
        "3 files, 1 script",
    ),
    (
        "plan-work",
        "Splits a feature into parts that can land alone.",
        "",
    ),
    ("read-logs", "Finds what went wrong in a long log.", ""),
    ("ask-first", "Lists what to ask before starting.", ""),
    (
        "tidy-branches",
        "Deletes branches that were merged.",
        "3 files, 1 script",
    ),
];
const TWENTY: &[&str] = &[
    "release-notes",
    "changelog",
    "triage",
    "db-migrate",
    skills::LONG,
    "look-closely",
    "review-pr",
    "write-docs",
    "ship-it",
    "name-things",
    "find-duplicates",
    "profile-page",
    "translate",
    "screenshots",
    "fix-flaky",
    "bump-packages",
    "check-links",
    "plan-work",
    "read-logs",
    "ask-first",
];

const SAMPLES: [Sample; 23] = [
    Sample {
        title: "Share the weekly metrics",
        name: "Weekly Metrics",
        asks_for: AsksFor::Tool {
            tone: QuestionTone::Caution,
            badge_icon: "globe",
            button: "Publish",
            with_state: false,
        },
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Publish the sprint board",
        name: "Sprint Board",
        asks_for: AsksFor::Tool {
            tone: QuestionTone::Caution,
            badge_icon: "globe",
            button: "Publish",
            with_state: true,
        },
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Take down the Q3 dashboard",
        name: "Q3 Revenue Dashboard",
        asks_for: AsksFor::Tool {
            tone: QuestionTone::Danger,
            badge_icon: "trash",
            button: "Unpublish",
            with_state: false,
        },
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Fix the slow query",
        name: "Postgres",
        asks_for: AsksFor::Extension,
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Move the reports to a new database",
        name: "Warehouse",
        asks_for: AsksFor::Extension,
        goes: Goes::Changes,
        change: |_, _| {},
    },
    Sample {
        title: "Draw the release calendar",
        name: "Calendar",
        asks_for: AsksFor::Extension,
        goes: Goes::Well,
        change: |request, _| {
            request.trouble = Some("GitHub didn't answer, so nothing was added.".into());
        },
    },
    Sample {
        title: "Go through every permission",
        name: "Everything",
        asks_for: AsksFor::Extension,
        goes: Goes::Well,
        change: |request, asked| {
            request.title = "Add Everything you could ever want from \
                acme/a-repository-with-quite-a-long-name-that-goes-on-and-on?"
                .into();
            asked.question.title = "Add Everything you could ever want?".into();
            asked.question.text = "Does a bit of all. ".repeat(20);
            let line = asked.question.extensions[0].may[0].clone();
            asked.question.extensions[0].may.extend(vec![line; 14]);
        },
    },
    Sample {
        title: "Set up the build server",
        name: "Builds",
        asks_for: AsksFor::Extension,
        goes: Goes::Stays,
        change: |request, _| {
            request.state = PermissionState::Approved;
            request.says = "You allowed this".into();
            request.title = "Adding Builds".into();
        },
    },
    Sample {
        title: "Sort the inbox",
        name: "Mail",
        asks_for: AsksFor::Extension,
        goes: Goes::Stays,
        change: |request, asked| {
            (request.format, asked.format) = (FORMAT + 1, FORMAT + 1);
        },
    },
    Sample {
        title: "Rotate the keys",
        name: "Vault",
        asks_for: AsksFor::Extension,
        goes: Goes::Stays,
        change: |request, _| {
            request.scopes.insert("own".into());
            request.where_to_answer = "Review it on the gateway's computer.".into();
        },
    },
    Sample {
        title: "Plan the week",
        name: "Notes",
        asks_for: AsksFor::Extension,
        goes: Goes::Stays,
        change: |request, _| {
            request.state = PermissionState::Done;
            request.says = "You added Notes from acme/tools".into();
        },
    },
    Sample {
        title: "Sum up the meeting",
        name: "Minutes",
        asks_for: AsksFor::Extension,
        goes: Goes::Stays,
        change: |request, _| {
            request.state = PermissionState::Declined;
            request.says = "You didn't add Minutes from acme/tools".into();
        },
    },
    Sample {
        title: "Publish the changelog",
        name: "Releases",
        asks_for: AsksFor::Extension,
        goes: Goes::Ended(PermissionEnd::Done, "You added Releases from acme/tools"),
        change: |_, _| {},
    },
    Sample {
        title: "Check the schedule",
        name: "Events",
        asks_for: AsksFor::Extension,
        goes: Goes::Ended(PermissionEnd::Over, "The request to add Events expired"),
        change: |_, _| {},
    },
    Sample {
        title: "Back up the photos",
        name: "Photos",
        asks_for: AsksFor::Extension,
        goes: Goes::Away,
        change: |_, _| {},
    },
    Sample {
        title: "Ship the next version",
        name: "release-notes",
        asks_for: AsksFor::Skills(&[&["release-notes"]]),
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Set up the new repository",
        name: "four skills",
        asks_for: AsksFor::Skills(&[&["release-notes", "changelog", "triage", "db-migrate"]]),
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Sort the backlog",
        name: "a skill that changes",
        asks_for: AsksFor::Skills(&[&["triage"], &["changelog"]]),
        goes: Goes::Changes,
        change: |_, _| {},
    },
    Sample {
        title: "Move the old notes",
        name: "skills that change",
        asks_for: AsksFor::Skills(&[
            &["release-notes", "changelog", "triage"],
            &["changelog"],
            &["triage", "db-migrate"],
        ]),
        goes: Goes::Changes,
        change: |_, _| {},
    },
    Sample {
        title: "Go through the whole change",
        name: "a long skill",
        asks_for: AsksFor::Skills(&[&[skills::LONG]]),
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Use everything there is",
        name: "twenty skills",
        asks_for: AsksFor::Skills(&[TWENTY]),
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Check the contract",
        name: "a skill with hidden characters",
        asks_for: AsksFor::Skills(&[&["look-closely"]]),
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Chart last month",
        name: "a skill that can't be read at first",
        asks_for: AsksFor::Skills(&[&[UNREADABLE]]),
        goes: Goes::Well,
        change: |_, _| {},
    },
];

pub(super) fn threads(
    app: DeviceId,
    now: u64,
    starts: impl Fn(&str, u64, bool) -> ThreadLog,
) -> Vec<(ThreadId, ThreadLog, PermissionId, Option<Asks>)> {
    let samples = (1..).zip(SAMPLES);
    let thread = |(ago, sample): (u64, Sample)| {
        let at = now.saturating_sub(ago * 2 * MINUTE);
        let (thread, permission) = (ThreadId::made_at(at), PermissionId::made_at(at));
        let mut log = starts(sample.title, at, sample.goes == Goes::Away);
        let asks = sample.asks(thread, at);
        let says = |text: &str| vec![Block::text(text)];
        let name = sample.name;
        for kind in [
            EventKind::UserMessage {
                id: MessageId::made_at(at),
                content: says(&match sample.asks_for {
                    AsksFor::Extension => {
                        format!("Can you install the {name} extension from acme/tools?")
                    }
                    AsksFor::Skills(_) => format!("Can you add {name} from {REPOSITORY}?"),
                    AsksFor::Automation => format!("Can you schedule {name}?"),
                    AsksFor::Tool {
                        tone: QuestionTone::Danger,
                        ..
                    } => format!("Can you take down the public link for {name}?"),
                    AsksFor::Tool { .. } => format!("Can you publish {name} so I can share it?"),
                }),
                device: Some(app),
                queued: false,
                from: None,
                artifact: None,
                reply_to: None,
            },
            EventKind::TurnStarted,
            EventKind::AgentMessage {
                id: MessageId::made_at(at + 1),
                content: says("Found it. It needs your okay."),
            },
            note(
                permission,
                None,
                match sample.asks_for {
                    AsksFor::Extension => format!(
                        "{} needs your permission to add {name} from acme/tools.",
                        agent()
                    ),
                    AsksFor::Skills(_) => format!(
                        "{} needs your permission to turn on {name} from {REPOSITORY}.",
                        agent()
                    ),
                    AsksFor::Automation => {
                        format!("{} wants to schedule {name}.", agent())
                    }
                    AsksFor::Tool {
                        tone: QuestionTone::Danger,
                        ..
                    } => format!("{} needs your permission to unpublish '{name}'.", agent()),
                    AsksFor::Tool { .. } => format!(
                        "{} needs your permission to publish '{name}' publicly.",
                        agent()
                    ),
                },
            ),
            EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
        ] {
            log.push(at, kind);
        }
        let live = match sample.goes {
            Goes::Ended(end, text) => {
                log.push(at + 1, note(permission, Some(end), text.into()));
                None
            }
            _ => Some(asks),
        };
        (thread, log, permission, live)
    };
    samples.map(thread).collect()
}

fn agent() -> &'static str {
    Harness::IN_MEH[0].short_name()
}

fn note(permission: PermissionId, end: Option<PermissionEnd>, text: String) -> EventKind {
    EventKind::Note {
        text,
        waits_for_you: false,
        permission: Some(NotePermission {
            id: permission,
            end,
        }),
    }
}

impl Sample {
    fn asks(&self, thread: ThreadId, at_ms: u64) -> Asks {
        let Self {
            title,
            name,
            asks_for,
            goes,
            ..
        } = *self;
        let mut request = PermissionRequest {
            thread,
            state: PermissionState::Waiting,
            scopes: ["admin".to_owned()].into(),
            format: 1,
            title: format!("Add {name} from acme/tools?"),
            says: format!("{} needs your permission", agent()),
            trouble: None,
            where_to_answer: "Review it in the desktop app.".into(),
            asked_ms: at_ms,
            target_artifact: None,
        };
        let mut question = match asks_for {
            AsksFor::Extension => question(name, title),
            AsksFor::Skills(versions) => {
                let asked = question_about_skills(versions, 0, title);
                request.format = asked.format;
                request.title = match versions[0] {
                    [_] => asked.question.title.clone(),
                    names => format!("Turn on {} skills from {REPOSITORY}?", names.len()),
                };
                asked
            }
            AsksFor::Automation => question(name, title),
            AsksFor::Tool {
                tone,
                badge_icon,
                button,
                with_state,
            } => {
                let asked = question_about_tool(name, title, tone, badge_icon, button, with_state);
                request.format = asked.format;
                request.scopes = ["operate".to_owned()].into();
                request.title = asked.question.title.clone();
                request.target_artifact = Some(ArtifactId::made_at(at_ms));
                asked
            }
        };
        (self.change)(&mut request, &mut question);
        Asks {
            request,
            question,
            asks_for,
            goes,
            fails_to_read: matches!(asks_for, AsksFor::Skills([[UNREADABLE]])),
        }
    }
}

impl Asks {
    pub(super) fn request(&self) -> &PermissionRequest {
        &self.request
    }

    pub(super) fn is_out_of_reach(&self, thread: ThreadId) -> bool {
        self.goes == Goes::Away && self.request.thread == thread
    }

    pub(super) fn is_waiting(&self) -> bool {
        self.request.state == PermissionState::Waiting
    }

    fn next(&self) -> Option<PermissionQuestion> {
        if self.goes != Goes::Changes {
            return None;
        }
        match self.asks_for {
            AsksFor::Extension => (self.question.hash == "first").then(|| replaces(self)),
            AsksFor::Skills(versions) => {
                let now = (0..versions.len()).find(|at| hash_of(*at) == self.question.hash)?;
                let asker = self.question.question.asker.as_ref()?;
                (now + 1 < versions.len())
                    .then(|| question_about_skills(versions, now + 1, &asker.thread_title))
            }
            AsksFor::Automation => None,
            AsksFor::Tool { .. } => None,
        }
    }

    fn skill(&self, id: &str, sum: &str) -> Option<&RequestedSkill> {
        let mut skills = self.question.question.skills.iter();
        let skill = skills.find(|skill| skill.id == id && skill.sum == sum);
        skill.filter(|_| self.is_waiting())
    }

    fn can_leave_out(&self, leaves_out: &BTreeSet<String>) -> bool {
        let skills = &self.question.question.skills;
        let is_there = |id: &String| skills.iter().any(|skill| skill.id == *id);
        leaves_out.iter().all(is_there)
            && (leaves_out.is_empty() || leaves_out.len() < skills.len())
    }

    fn what(&self, leaves_out: &BTreeSet<String>) -> String {
        let skills = self.question.question.skills.iter();
        let chosen = skills.filter(|skill| !leaves_out.contains(&skill.id));
        let chosen: Vec<_> = chosen.map(|skill| &*skill.name).collect();
        match self.asks_for {
            AsksFor::Extension => {
                let title = self.request.title.trim_end_matches('?');
                title.trim_start_matches("Add ").to_owned()
            }
            AsksFor::Skills(_) => format!("{} from {REPOSITORY}", in_words(&chosen)),
            AsksFor::Automation => self
                .question
                .question
                .automation
                .as_ref()
                .map(|a| a.name.clone())
                .unwrap_or_else(|| self.request.title.clone()),
            AsksFor::Tool { .. } => self.request.title.clone(),
        }
    }

    fn verbs(&self) -> [&'static str; 3] {
        match self.asks_for {
            AsksFor::Extension => ["Adding", "You added", "You didn't add"],
            AsksFor::Skills(_) => ["Turning on", "You turned on", "You didn't turn on"],
            AsksFor::Automation => ["Scheduling", "You scheduled", "You didn't schedule"],
            AsksFor::Tool {
                tone: QuestionTone::Danger,
                ..
            } => ["Unpublishing", "You unpublished", "You didn't unpublish"],
            AsksFor::Tool { .. } => ["Publishing", "You published", "You didn't publish"],
        }
    }
}

pub(super) fn automation_asks(
    thread: ThreadId,
    auto_q: AutomationQuestion,
    owner_name: &str,
    now: u64,
) -> Asks {
    let title = format!("Schedule {}?", auto_q.name);
    let question = Question {
        title: title.clone(),
        text: format!("{owner_name} wants to schedule an automation."),
        button: "Allow".into(),
        asker: Some(Asker {
            agent: agent().into(),
            thread_title: owner_name.to_owned(),
        }),
        automation: Some(Box::new(auto_q)),
        ..Question::default()
    };
    let format = question.format();
    let request = PermissionRequest {
        thread,
        state: PermissionState::Waiting,
        scopes: ["admin".to_owned()].into(),
        format,
        title,
        says: format!("{owner_name} wants to schedule an automation"),
        trouble: None,
        where_to_answer: "Review it in the desktop app.".into(),
        asked_ms: now.saturating_sub(5 * MINUTE),
        target_artifact: None,
    };
    Asks {
        request,
        question: PermissionQuestion {
            format,
            question,
            hash: "automation-v1".into(),
        },
        asks_for: AsksFor::Automation,
        goes: Goes::Well,
        fails_to_read: false,
    }
}

fn in_words(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn hash_of(version: usize) -> String {
    format!("version {version}")
}

fn question_about_skills(
    versions: &[&[&str]],
    at: usize,
    thread_title: &str,
) -> PermissionQuestion {
    let names = versions[at];
    let skill = |name: &&str| {
        let found = SKILLS.iter().find(|(id, _, _)| id == name);
        let (name, about, contents) = *found.unwrap_or(&(name, "", ""));
        RequestedSkill {
            id: name.into(),
            name: name.into(),
            about: about.into(),
            sum: format!("{name} in {}", hash_of(at)),
            contents: contents.into(),
        }
    };
    let (what, text, others) = match names {
        [one] => (
            *one,
            "Your agents can use it in every project.",
            "Its other skills stay off.",
        ),
        _ => (
            "skills",
            "Your agents can use them in every project. Open one to read it.",
            "What you leave out is listed there, off.",
        ),
    };
    let question = Question {
        title: format!("Turn on {what} from {REPOSITORY}?"),
        text: text.into(),
        button: "Turn on".into(),
        skills: names.iter().map(skill).collect(),
        source: Some(Source {
            repository: REPOSITORY.into(),
            detail: format!(
                "Commit 0a1b2c3. Also adds {REPOSITORY} to your repositories. {others}"
            ),
            words: format!("{REPOSITORY} at 0a1b2c3"),
            url: format!("https://github.com/{REPOSITORY}/tree/0a1b2c3"),
        }),
        asker: Some(Asker {
            agent: agent().into(),
            thread_title: thread_title.into(),
        }),
        ..Question::default()
    };
    PermissionQuestion {
        format: question.format(),
        question,
        hash: hash_of(at),
    }
}

fn question_about_tool(
    name: &str,
    thread_title: &str,
    tone: QuestionTone,
    badge_icon: &str,
    button: &str,
    with_state: bool,
) -> PermissionQuestion {
    let line = |icon: &str, words: &str, more: Option<&str>| Line {
        icon: icon.into(),
        words: words.into(),
        more: more.map(str::to_owned),
        ..Line::default()
    };
    let is_danger = tone == QuestionTone::Danger;
    let title = if is_danger {
        format!("Unpublish '{name}'?")
    } else {
        format!("Publish '{name}' publicly?")
    };
    let text = if is_danger {
        "Takes the public page offline immediately. Anyone opening the link will see 404."
    } else {
        "Uploads a snapshot of this artifact and returns a public URL anyone with the link can view."
    };
    let caution = if is_danger {
        "Existing bookmarks and shared links to this page will stop working immediately."
    } else if with_state {
        "Everything in this artifact's files and saved state becomes public. Anyone with the link can view it."
    } else {
        "Everything in this artifact's files becomes public. Anyone with the link can view it."
    };
    let mut may = vec![
        line("globe", "Host: share.meh.tools", None),
        line("file-text", &format!("Artifact: '{name}' (v3)"), None),
    ];
    if with_state {
        may.push(line(
            "database",
            "Includes saved state (rev 4)",
            Some("Saved widget data in meh.state will be embedded in the public snapshot."),
        ));
    } else if !is_danger {
        may.push(line("database", "Files only (saved state excluded)", None));
    }
    let question = Question {
        title,
        text: text.into(),
        caution: Some(caution.into()),
        tone: Some(tone),
        badge_icon: Some(badge_icon.into()),
        button: button.into(),
        extensions: vec![Asked {
            name: "Public Artifacts".into(),
            brings: vec![],
            may,
            runs: None,
        }],
        asker: Some(Asker {
            agent: agent().into(),
            thread_title: thread_title.into(),
        }),
        ..Question::default()
    };
    PermissionQuestion {
        format: question.format(),
        question,
        hash: format!("tool-{name}"),
    }
}

fn question(name: &str, thread_title: &str) -> PermissionQuestion {
    let line = |icon: &str, words: &str| Line {
        icon: icon.into(),
        words: words.into(),
        ..Line::default()
    };
    let runs = Line {
        more: Some("node server.mjs --readonly".into()),
        is_program: true,
        ..line("terminal", "Run a program on your devices")
    };
    let question = Question {
        title: format!("Add {name}?"),
        text: "Look at your tables and run queries.".into(),
        button: "Add".into(),
        extensions: vec![Asked {
            name: name.into(),
            brings: vec![
                line("panel-right", "A panel beside your threads"),
                line("wrench", "Tools for your agents"),
            ],
            may: vec![
                runs,
                line("file-text", "Read any file in a thread's worktree"),
                line(
                    "log-in",
                    "Sign in to db.example.com and read from your account",
                ),
            ],
            runs: None,
        }],
        source: Some(Source {
            repository: "acme/tools".into(),
            detail:
                "Commit 0a1b2c3. Also adds acme/tools to your repositories, so updates are found."
                    .into(),
            words: "acme/tools at 0a1b2c3".into(),
            url: "https://github.com/acme/tools/tree/0a1b2c3".into(),
        }),
        asker: Some(Asker {
            agent: agent().into(),
            thread_title: thread_title.into(),
        }),
        ..Question::default()
    };
    PermissionQuestion {
        question,
        hash: "first".into(),
        format: 1,
    }
}

fn replaces(asks: &Asks) -> PermissionQuestion {
    let mut now = asks.question.clone();
    now.hash = "second".into();
    now.question.title = now.question.title.replacen("Add", "Replace", 1);
    now.question.button = "Replace".into();
    now.question.text =
        "The one you have goes, with its sign-in, notes and settings. This one starts fresh."
            .into();
    now
}

fn changes(world: &mut World, thread: ThreadId, permission: PermissionId) {
    let request = world.permissions.get(&permission);
    let waiting = request.is_some_and(Asks::is_waiting);
    let request = request.map(|asks| Box::new(asks.request.clone()));
    let news = News::Permission {
        permission,
        request,
    };
    if !waiting && world.index.notifications.unread.remove(&thread).is_some() {
        world.broadcast(Told::News(News::Notified {
            thread,
            notification: None,
        }));
    }
    world.index.apply(news.clone());
    world.broadcast(Told::News(news));
    let Some(before) = world.index.threads.get(&thread).cloned() else {
        return;
    };
    let Some(mut listed) = world
        .threads
        .get(&thread)
        .map(|log| log.listed_after(before))
    else {
        return;
    };
    listed.asks_permission(world.index.open_permission(thread));
    world.index.threads.insert(thread, listed.clone());
    let listed = Box::new(listed);
    world.broadcast(Told::News(News::Thread { thread, listed }));
}

impl Mock {
    pub(super) fn handle_permission_ask(
        &self,
        name: &'static str,
        body: Value,
    ) -> Result<Value, ClientError> {
        match name {
            GetPermission::NAME => {
                let GetPermission { permission } = parse(body)?;
                let world = self.lock();
                let asks = world.permissions.get(&permission).ok_or_else(unavailable)?;
                reply(&asks.question)
            }
            ReadRequestedSkill::NAME => {
                let ReadRequestedSkill {
                    permission,
                    id,
                    sum,
                } = parse(body)?;
                let mut world = self.lock();
                let asks = world.permissions.get_mut(&permission);
                let asks = asks.ok_or_else(unavailable)?;
                if std::mem::take(&mut asks.fails_to_read) {
                    return Err(unavailable());
                }
                let skill = asks.skill(&id, &sum).ok_or_else(unavailable)?;
                reply(&skills::read_requested(skill))
            }
            ReadRequestedSkillFile::NAME => {
                let ReadRequestedSkillFile {
                    permission,
                    id,
                    sum,
                    path,
                } = parse(body)?;
                let world = self.lock();
                let asks = world.permissions.get(&permission);
                let skill = asks.and_then(|asks| asks.skill(&id, &sum));
                skill.ok_or_else(unavailable)?;
                reply(&skills::read_file(&path))
            }
            ApprovePermission::NAME => {
                let ApprovePermission {
                    permission,
                    hash,
                    format,
                    leaves_out,
                    automation,
                } = parse(body)?;
                let mut world = self.lock();
                let asks = world.permissions.get_mut(&permission);
                let asks = asks
                    .filter(|its| its.is_waiting())
                    .ok_or_else(unavailable)?;
                if let Some(next) = asks.next() {
                    asks.question = next;
                }
                if format < asks.question.format {
                    return Err(ClientError::Refused {
                        code: ErrorCode::Refused,
                        message: TOO_OLD_TO_SHOW.into(),
                    });
                }
                if hash != asks.question.hash {
                    let changed = Some(ChangedPermission {
                        why: CHANGED.into(),
                        now: asks.question.clone(),
                    });
                    return reply(&ApprovalAnswer { changed });
                }
                if !asks.can_leave_out(&leaves_out) {
                    return Err(unavailable());
                }
                let auto_question = asks.question.question.automation.clone();
                let (mut what, [doing, done, _]) = (asks.what(&leaves_out), asks.verbs());
                if let Some(auto_q) = auto_question {
                    what = automations::apply_approved_automation(
                        &mut world,
                        &auto_q,
                        automation.as_deref(),
                    )?;
                }
                let asks = world.permissions.get_mut(&permission).unwrap();
                asks.request.state = PermissionState::Approved;
                asks.request.says = "You allowed this".into();
                asks.request.title = format!("{doing} {what}");
                asks.request.trouble = None;
                let thread = asks.request.thread;
                changes(&mut world, thread, permission);
                drop(world);
                let mock = self.clone();
                let says = format!("{done} {what}");
                let ends = move || mock.ends_permission(permission, PermissionEnd::Done, &says);
                match self.pacing() {
                    Pacing::Instant => ends(),
                    Pacing::Interactive => {
                        tokio::spawn(async move {
                            tokio::time::sleep(LATER * 3).await;
                            ends();
                        });
                    }
                }
                reply(&ApprovalAnswer::default())
            }
            DeclinePermission::NAME => {
                let DeclinePermission { permission } = parse(body)?;
                let asks = {
                    let world = self.lock();
                    let asks = world.permissions.get(&permission);
                    let asks = asks.filter(|its| its.is_waiting());
                    asks.map(|its| {
                        let [_, _, declined] = its.verbs();
                        format!("{declined} {}", its.what(&BTreeSet::new()))
                    })
                };
                if let Some(says) = asks {
                    self.ends_permission(permission, PermissionEnd::Declined, &says);
                }
                reply(&())
            }
            _ => Err(unavailable()),
        }
    }

    fn ends_permission(&self, permission: PermissionId, end: PermissionEnd, says: &str) {
        let mut world = self.lock();
        let Some(asks) = world.permissions.get_mut(&permission) else {
            return;
        };
        let thread = asks.request.thread;
        if asks.goes == Goes::Away {
            asks.request.state = match end {
                PermissionEnd::Declined => PermissionState::Declined,
                _ => PermissionState::Done,
            };
            asks.request.says = says.into();
            return changes(&mut world, thread, permission);
        }
        world.permissions.remove(&permission);
        drop(world);
        self.append_event(thread, note(permission, Some(end), says.into()));
        changes(&mut self.lock(), thread, permission);
    }
}
