use super::{LATER, Mock, Pacing, World, fixtures::ThreadLog, parse, reply};
use meh_client::link::{Told, unavailable};
use meh_link::{
    api::{
        Endpoint as _, News,
        permissions::{
            ApprovalAnswer, ApprovePermission, Asked, Asker, ChangedPermission, DeclinePermission,
            FORMAT, GetPermission, Line, PermissionQuestion, PermissionRequest, PermissionState,
            Question, Source,
        },
    },
    client::ClientError,
};
use meh_proto::{
    content::Block,
    event::{EventKind, NotePermission, PermissionEnd, TurnEnd, Usage},
    id::{DeviceId, MessageId, PermissionId, ThreadId},
    profile::Harness,
};
use serde_json::Value;
use std::collections::BTreeMap;

const MINUTE: u64 = 60_000;
const CHANGED: &str = "It isn't the same as when you opened this, so nothing was done.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Goes {
    Well,
    Changes,
    Stays,
    Away,
    Ended(PermissionEnd, &'static str),
}

pub(super) struct Asks {
    request: PermissionRequest,
    question: PermissionQuestion,
    goes: Goes,
}

pub(super) type Permissions = BTreeMap<PermissionId, Asks>;

struct Sample {
    title: &'static str,
    name: &'static str,
    goes: Goes,
    change: fn(&mut PermissionRequest, &mut PermissionQuestion),
}

const SAMPLES: [Sample; 12] = [
    Sample {
        title: "Fix the slow query",
        name: "Postgres",
        goes: Goes::Well,
        change: |_, _| {},
    },
    Sample {
        title: "Move the reports to a new database",
        name: "Warehouse",
        goes: Goes::Changes,
        change: |_, _| {},
    },
    Sample {
        title: "Draw the release calendar",
        name: "Calendar",
        goes: Goes::Well,
        change: |request, _| {
            request.trouble = Some("GitHub didn't answer, so nothing was added.".into());
        },
    },
    Sample {
        title: "Go through every permission",
        name: "Everything",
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
        goes: Goes::Stays,
        change: |request, asked| {
            (request.format, asked.format) = (FORMAT + 1, FORMAT + 1);
        },
    },
    Sample {
        title: "Rotate the keys",
        name: "Vault",
        goes: Goes::Stays,
        change: |request, _| {
            request.scopes.insert("own".into());
            request.where_to_answer = "Review it on the gateway's computer.".into();
        },
    },
    Sample {
        title: "Plan the week",
        name: "Notes",
        goes: Goes::Stays,
        change: |request, _| {
            request.state = PermissionState::Done;
            request.says = "You added Notes from acme/tools".into();
        },
    },
    Sample {
        title: "Sum up the meeting",
        name: "Minutes",
        goes: Goes::Stays,
        change: |request, _| {
            request.state = PermissionState::Declined;
            request.says = "You didn't add Minutes from acme/tools".into();
        },
    },
    Sample {
        title: "Publish the changelog",
        name: "Releases",
        goes: Goes::Ended(PermissionEnd::Done, "You added Releases from acme/tools"),
        change: |_, _| {},
    },
    Sample {
        title: "Check the schedule",
        name: "Events",
        goes: Goes::Ended(PermissionEnd::Over, "The request to add Events expired"),
        change: |_, _| {},
    },
    Sample {
        title: "Back up the photos",
        name: "Photos",
        goes: Goes::Away,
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
                content: says(&format!(
                    "Can you install the {name} extension from acme/tools?"
                )),
                device: Some(app),
                queued: false,
                from: None,
            },
            EventKind::TurnStarted,
            EventKind::AgentMessage {
                id: MessageId::made_at(at + 1),
                content: says("Found it. It needs your okay."),
            },
            note(
                permission,
                None,
                format!(
                    "{} needs your permission to add {name} from acme/tools.",
                    agent()
                ),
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
            title, name, goes, ..
        } = *self;
        let mut request = PermissionRequest {
            thread,
            state: PermissionState::Waiting,
            scopes: ["admin".to_owned()].into(),
            format: FORMAT,
            title: format!("Add {name} from acme/tools?"),
            says: format!("{} needs your permission", agent()),
            trouble: None,
            where_to_answer: "Review it in the desktop app.".into(),
            asked_ms: at_ms,
        };
        let mut question = question(name, title);
        (self.change)(&mut request, &mut question);
        Asks {
            request,
            question,
            goes,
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
        format: FORMAT,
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
            ApprovePermission::NAME => {
                let ApprovePermission {
                    permission,
                    hash,
                    format,
                    leaves_out: _,
                } = parse(body)?;
                let mut world = self.lock();
                let asks = world.permissions.get_mut(&permission);
                let asks = asks
                    .filter(|its| its.is_waiting())
                    .ok_or_else(unavailable)?;
                if asks.goes == Goes::Changes && asks.question.hash == "first" {
                    asks.question = replaces(asks);
                }
                if hash != asks.question.hash || format < asks.question.format {
                    let changed = Some(ChangedPermission {
                        why: CHANGED.into(),
                        now: asks.question.clone(),
                    });
                    return reply(&ApprovalAnswer { changed });
                }
                let what = asks.request.title.trim_end_matches('?').to_owned();
                asks.request.state = PermissionState::Approved;
                asks.request.says = "You allowed this".into();
                asks.request.title = what.replacen("Add", "Adding", 1);
                asks.request.trouble = None;
                let thread = asks.request.thread;
                changes(&mut world, thread, permission);
                drop(world);
                let mock = self.clone();
                let says = what.replacen("Add", "You added", 1);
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
                    asks.map(|its| its.request.title.trim_end_matches('?').to_owned())
                };
                if let Some(what) = asks {
                    let says = what.replacen("Add", "You didn't add", 1);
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
