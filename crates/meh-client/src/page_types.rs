mod themes;

use crate::{
    automations::AutomationFindingRow,
    client_state::Ended,
    column::Column,
    conversation_status::{OnPage, OutOfReach},
    corners::{Bubble, Corners},
    display_names::{Names, ProfileName},
    hold_reason::Held,
    html_page::{FrameCommand, FrameEvent},
    icons,
    outbox::{Item, Row},
    permissions::{PermissionRow, PermissionStage},
    pull_request::Together,
    sidebar,
    sizes::{PhoneSizes, PhoneTextSizes, TextSizes},
    subthreads,
    task_output::{Printed, Says, tests::every as every_printed},
    theme::{Theme, ThemePalette},
    unavailable::{Absent, Why},
    webview_inbound::{About, BlockRef, Place, WebviewCall},
    webview_outbound::{
        Answering, AppReply, BesideBlock, Comes, ConversationView, GalleryEntry, Host, Platform,
        WebviewMessage,
    },
    workflow::WorkflowProgress,
};
use meh_link::{
    api::{
        ScreenRef,
        thread_activity::{
            IntervalState, MergeStatus, PlanStatus as PagePlanStatus, RunState, ThreadActivities,
            ThreadDetails, WaitingOn,
        },
        views::{ActionResult, PageFiles},
    },
    document::DocumentOptions,
};
use meh_proto::{
    compact_events::outline,
    content::{Block, Data, Looks},
    event::{
        Awaited, BackgroundTask, Checks, Event, EventKind, FileChange, LiveStatusEffect, PrState,
        PrStatus, PullRequest, Sender, Step, StepKind, StepStatus, TurnEnd, Usage, Wait, WakeUp,
        samples::{self, every_kind, every_live, id},
    },
    pr::{
        PrCard, Size,
        display::{PrDisplay, Tone, icon, samples::every as every_pull_request, tone},
    },
    pr_card_view::PrCardView,
    text_search::Matches,
    thread::{Needs, State},
    ui::{
        artifact::MAX_ARTIFACT_BRIDGE_BYTES,
        html_page::{MAX_MESSAGE_BYTES, MAX_STATE_BYTES, PageEvent, PageRequest},
    },
    widget::{Widget, WidgetBlock, WidgetLink, WidgetRow, WidgetStat, WidgetTone},
};
use meh_testing::generated_file_is_current;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    any::TypeId,
    collections::{BTreeMap, BTreeSet, HashSet},
};
use ts_rs::{Config, TS, TypeVisitor};

const TYPES: &str = "../../web/conversation/src/proto.ts";
const STATUSES: &str = "../../web/conversation/src/pr-status.ts";
const LIVE_STATUS: &str = "../../web/conversation/src/live-status.ts";
const PR_STATUS_FOR_EXTENSIONS: &str = "../../web/conversation/src/frame/pr-status.ts";
const LIMITS_OF_A_PAGE: &str = "../../web/conversation/src/frame/limits.ts";
const SAMPLES: &str = "../../web/conversation/test/from-rust.ts";
const COLUMN_FOR_THE_PAGE: &str = "../../web/conversation/src/column.css";
const COLUMN_FOR_SWIFT: &str = "../../ios/Meh/Column.swift";
const CORNERS_FOR_THE_PAGE: &str = "../../web/conversation/src/corners.css";
const CORNERS_FOR_SWIFT: &str = "../../ios/Meh/CornerRadius.swift";
const SIZES_FOR_SWIFT: &str = "../../ios/Meh/Sizes.swift";
const ICONS_FOR_SWIFT: &str = "../../ios/Meh/Icons.swift";
const TOKENS_FOR_EXTENSIONS: &str = "../../web/conversation/src/frame/tokens.css";
const FOR_AN_EXTENSION: &str = "../meh-extensions/thread_activity.d.ts";
const WIDTH: usize = 100;

struct Types {
    config: Config,
    seen: HashSet<TypeId>,
    bodies: BTreeMap<String, String>,
    inlined: Vec<(String, String)>,
}

impl Types {
    fn new() -> Self {
        Self {
            config: Config::new().with_large_int("number"),
            seen: HashSet::new(),
            bodies: BTreeMap::new(),
            inlined: vec![],
        }
    }

    fn with<T: TS + 'static>(mut self) -> Self {
        self.visit::<T>();
        self
    }

    fn written(&self) -> String {
        let types = self.bodies.iter().map(|(name, body)| {
            let body = self.inlined.iter().fold(body.clone(), |body, (name, its)| {
                body.replace(&format!("({its})"), name)
            });
            let body = left_out_instead_of_null(&body.replace(", }", " }"));
            format!("export type {name} ={};\n", laid_out(&body))
        });
        types.collect::<Vec<_>>().join("\n")
    }
}

impl TypeVisitor for Types {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if !self.seen.insert(TypeId::of::<T>()) {
            return;
        }
        if T::output_path().is_some() {
            let (name, body) = (T::ident(&self.config), T::inline(&self.config));
            if T::IS_ENUM {
                self.inlined.push((name.clone(), body.clone()));
            }
            let other = self.bodies.insert(name.clone(), body.clone());
            let is_the_same = other.is_none_or(|other| other == body);
            assert!(is_the_same, "two types are called {name}");
        }
        T::visit_dependencies(self);
        T::visit_generics(self);
    }
}

fn split<'a>(text: &'a str, between: &str) -> Vec<&'a str> {
    let (mut parts, mut from, mut depth) = (vec![], 0, 0_usize);
    for (at, c) in text.char_indices() {
        match c {
            '{' | '(' | '<' | '[' => depth += 1,
            '}' | ')' | '>' | ']' => depth -= 1,
            _ if depth == 0 && at >= from && text[at..].starts_with(between) => {
                parts.push(&text[from..at]);
                from = at + between.len();
            }
            _ => {}
        }
    }
    parts.push(&text[from..]);
    parts
}

fn laid_out(body: &str) -> String {
    let kinds = split(body, " | ");
    if kinds.len() > 1 && body.len() > WIDTH {
        return kinds.iter().map(|kind| format!("\n  | {kind}")).collect();
    }
    let fields = body.strip_prefix("{ ").and_then(|b| b.strip_suffix(" }"));
    match fields {
        Some(fields) if body.len() > WIDTH => {
            let fields = split(fields, ", ");
            let lines = fields.iter().map(|field| format!("  {field};\n"));
            format!(" {{\n{}}}", lines.collect::<String>())
        }
        _ => format!(" {body}"),
    }
}

fn left_out_instead_of_null(body: &str) -> String {
    let mut parts = body.split("?: ");
    let mut whole = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let mut depth = 0;
        let end = part.find(|c| {
            match c {
                '{' | '(' | '<' | '[' => depth += 1,
                '}' | ')' | '>' | ']' => depth -= 1,
                _ => {}
            }
            depth < 0 || depth == 0 && c == ','
        });
        let (its, rest) = part.split_at(end.unwrap_or(part.len()));
        let (its, space) = its.strip_suffix(' ').map_or((its, ""), |its| (its, " "));
        let its = its.strip_suffix(" | null").unwrap_or(its);
        whole.extend(["?: ", its, space, rest]);
    }
    whole
}

fn fields(value: &Value, at: &str, found: &mut Vec<(String, String)>) {
    match value {
        Value::Object(its) => {
            for (name, value) in its {
                found.push((at.to_owned(), name.clone()));
                fields(value, &format!("{at}/{name}"), found);
            }
        }
        Value::Array(its) => {
            for (i, value) in its.iter().enumerate() {
                fields(value, &format!("{at}/{i}"), found);
            }
        }
        _ => {}
    }
}

fn with_as_little_as_it_can<T: Serialize + DeserializeOwned>(full: &T) -> T {
    let mut json = serde_json::to_value(full).unwrap();
    let mut found = vec![];
    fields(&json, "", &mut found);
    let is_fine = |json: &Value| T::deserialize(json).is_ok();
    for (at, name) in found {
        let mut without = json.clone();
        let Some(Value::Object(its)) = without.pointer_mut(&at) else {
            continue;
        };
        its.remove(&name);
        if is_fine(&without) {
            json = without;
        }
    }
    serde_json::from_value(json).unwrap()
}

fn full_and_not<T: Serialize + DeserializeOwned + PartialEq>(every: Vec<T>) -> Vec<T> {
    let both = |full: T| {
        let little = with_as_little_as_it_can(&full);
        let little = (little != full).then_some(little);
        [Some(full), little].into_iter().flatten()
    };
    every.into_iter().flat_map(both).collect()
}

fn events() -> Vec<Event> {
    let kinds = full_and_not(every_kind()).into_iter();
    let event = |(seq, kind)| Event {
        seq,
        at_ms: 1,
        kind,
    };
    (1..).zip(kinds).map(event).collect()
}

fn on_page() -> Vec<OnPage> {
    let summary = |title| {
        let mut summary = sidebar::tests::summary(title);
        summary.profile = id(1);
        summary
    };
    let mut has_pr = summary("Fix the race");
    has_pr.pr = asked_for_changes();
    has_pr.background = vec![BackgroundTask {
        id: "text".into(),
        subject: "text".into(),
        since_ms: Some(1),
        is_left: false,
        helper: None,
    }];
    has_pr.waits = vec![Wait {
        id: id(1),
        what: Awaited::Checks { pr: None },
        text: "text".into(),
        until_ms: 1,
        has_deadline: true,
        is_automatic: false,
        auto_track: Default::default(),
    }];
    has_pr.wake_ups = vec![WakeUp {
        id: "text".into(),
        text: "text".into(),
        at_ms: Some(1),
    }];
    let cut_off = OutOfReach {
        says: "text".into(),
        since_ms: 1,
    };
    let known = BTreeMap::new();
    vec![
        OnPage::new(&has_pr, None, None, false, &known),
        OnPage::new(
            &summary("Compare phones"),
            Some(1),
            Some(&cut_off),
            true,
            &known,
        ),
    ]
}

fn several_pull_requests() -> Option<Together> {
    let mut summary = sidebar::tests::summary("text");
    summary.pr = asked_for_changes();
    summary.other_prs = every_pull_request().into_iter().take(1).collect();
    Together::of(&summary)
}

fn asked_for_changes() -> Option<PullRequest> {
    Some(PullRequest {
        node: String::new(),
        title: String::new(),
        number: 1,
        url: "https://example.com/1".into(),
        state: PrState::Open,
        checks: Checks::Passing,
        changes_requested: true,
        status: PrStatus::of(PrState::Open, Checks::Passing, true),
    })
}

fn pulls() -> String {
    let lines = every_pull_request().into_iter().map(|pr| {
        let sample = serde_json::to_string(&(&pr, PrDisplay::from(&pr))).unwrap();
        format!("  {sample},\n")
    });
    let lines = lines.collect::<String>();
    format!("\nexport const pulls: [PullRequest, PullRequestDrawn][] = [\n{lines}];\n")
}

fn prints() -> String {
    let words = |says| match says {
        Says::Line(words) | Says::When(words) => words,
    };
    let lines = every_printed().into_iter().map(|(printed, now)| {
        let says = [false, true].map(|is_open| printed.says(is_open, now).map(words));
        let sample = serde_json::to_string(&(&printed, now, says)).unwrap();
        format!("  {sample},\n")
    });
    let lines = lines.collect::<String>();
    let says = "[closed: string | null, open: string | null]";
    format!("\nexport const prints: [Printed, now: number, {says}][] = [\n{lines}];\n")
}

fn statuses() -> String {
    let lines = PrStatus::ALL.map(|status| {
        let [is, icon, tone, says] = [
            json!(status),
            json!(icon(status)),
            json!(tone(status)),
            json!(status.words()),
        ];
        let is = is.as_str().unwrap();
        format!("  {is}: {{ icon: {icon}, tone: {tone}, says: {says} }},\n")
    });
    let lines = lines.concat();
    format!(
        "import type {{ IconName }} from \"./dom.ts\";
import type {{ PrStatus, Tone }} from \"./proto.ts\";

export const PR: Record<PrStatus, {{ icon: IconName; tone: Tone; says: string }}> = {{
{lines}}};
"
    )
}

fn live_status() -> String {
    let mut clears_thought = BTreeSet::new();
    let mut clears_trouble = BTreeSet::new();
    for kind in every_kind() {
        let name = serde_json::to_value(&kind).unwrap()["kind"]
            .as_str()
            .unwrap()
            .to_owned();
        match kind.live_status_effect() {
            LiveStatusEffect::ClearAll => {
                clears_thought.insert(name.clone());
                clears_trouble.insert(name);
            }
            LiveStatusEffect::ClearTrouble => {
                clears_trouble.insert(name);
            }
            LiveStatusEffect::Keep => {}
        }
    }
    let list = |names: &BTreeSet<String>| {
        names
            .iter()
            .map(|name| format!("  {},\n", json!(name)))
            .collect::<String>()
    };
    format!(
        "import type {{ Event }} from \"./proto.ts\";\n\n\
         export const CLEARS_THOUGHT: ReadonlySet<Event[\"kind\"]> = new Set([\n{}]);\n\n\
         export const CLEARS_TROUBLE: ReadonlySet<Event[\"kind\"]> = new Set([\n{}]);\n",
        list(&clears_thought),
        list(&clears_trouble),
    )
}

fn pr_status_for_extensions() -> String {
    let lines = PrStatus::ALL.map(|status| {
        let key = json!(MergeStatus::from(status));
        let key = key.as_str().unwrap();
        let icon = json!(icon(status));
        let color = match tone(status) {
            Tone::Failed => "failed",
            Tone::Quiet => "quiet",
            Tone::Open => "green",
            Tone::Queued => "needs-you",
            Tone::Merged => "magenta",
        };
        let color = json!(color);
        let says = json!(status.words());
        format!("  {key}: [{icon}, {color}, {says}],\n")
    });
    let lines = lines.concat();
    format!(
        "import type {{ IconName }} from \"./icons.ts\";

export const PR_STATUS = {{
{lines}}} as const satisfies Record<string, readonly [IconName, string, string]>;

export type PrStatusName = keyof typeof PR_STATUS;
"
    )
}

fn made() -> Vec<PrCardView> {
    let pr = PullRequest {
        title: "Title".into(),
        ..asked_for_changes().unwrap()
    };
    let card = PrCard {
        number: pr.number,
        url: pr.url.clone(),
        title: pr.title.clone(),
        state: pr.state,
        status: Some(PrStatus::Ready),
        size: Some(Size {
            files: 1,
            added: 2,
            removed: 3,
        }),
        trouble: Some("text".into()),
    };
    let merged = PullRequest {
        state: PrState::Merged,
        status: PrStatus::Merged,
        ..pr.clone()
    };
    [
        PrCardView::by(&pr, Some(&card)),
        PrCardView::by(&merged, None),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn subthreads_now() -> Vec<subthreads::Now> {
    let full = subthreads::Now {
        title: "text".into(),
        began_ms: 1,
        state: State::NeedsYou,
        is_working: false,
        is_away: false,
        asks: Some("text".into()),
        device: Some(subthreads::SubthreadDevice {
            name: "desk".into(),
            icon: "system-mac".into(),
        }),
        profile: Some(subthreads::SubthreadProfile {
            name: "Codex".into(),
            icon: "agent-codex".into(),
        }),
        project: Some(subthreads::SubthreadProject {
            name: "web".into(),
            icon: crate::project_icon::ProjectIcon::Monogram {
                label: "W".into(),
                tint: 0,
                image: None,
                glyph: None,
            },
        }),
        pr: several_pull_requests(),
    };
    let with_image = subthreads::Now {
        title: "text".into(),
        began_ms: 1,
        state: State::Working,
        is_working: true,
        is_away: false,
        asks: None,
        device: None,
        profile: None,
        project: Some(subthreads::SubthreadProject {
            name: "api".into(),
            icon: crate::project_icon::ProjectIcon::Monogram {
                label: "A".into(),
                tint: 2,
                image: Some(meh_link::icons::Icon {
                    sum: "0123456789abcdef".into(),
                    fades_on_dark: true,
                    fades_on_light: false,
                }),
                glyph: None,
            },
        }),
        pr: None,
    };
    let chat = subthreads::Now {
        title: "text".into(),
        began_ms: 1,
        state: State::Working,
        is_working: true,
        is_away: false,
        asks: None,
        device: None,
        profile: None,
        project: Some(subthreads::SubthreadProject {
            name: "Chats".into(),
            icon: crate::project_icon::ProjectIcon::Chat,
        }),
        pr: None,
    };
    let little = subthreads::Now {
        title: "text".into(),
        began_ms: 1,
        state: State::Working,
        is_working: true,
        is_away: true,
        asks: None,
        device: None,
        profile: None,
        project: None,
        pr: None,
    };
    vec![full, with_image, chat, little]
}

fn listed<T: TS + Serialize>(name: &str, samples: &[T]) -> String {
    let lines = samples.iter().map(|sample| {
        let json = serde_json::to_string(sample).unwrap();
        format!("  {json},\n")
    });
    let of = T::ident(&Config::new());
    let lines = lines.collect::<String>();
    format!("\nexport const {name}: {of}[] = [\n{lines}];\n")
}

fn told() -> Vec<Vec<Event>> {
    let text = |text: &str| vec![Block::text(text)];
    let says = |id, said| EventKind::AgentMessage {
        id: self::id(id),
        content: text(said),
    };
    let asks = |id, said| EventKind::UserMessage {
        id: self::id(id),
        content: text(said),
        device: Some(self::id(1)),
        queued: false,
        from: None,
        artifact: None,
        reply_to: None,
    };
    let step = |id: &str, status, files: &[(&str, u32)], result| {
        let file = |(path, added): &(&str, u32)| FileChange {
            path: (*path).into(),
            added: *added,
            removed: 1,
        };
        EventKind::Step(Step {
            id: id.into(),
            kind: match files {
                [] => StepKind::Run,
                _ => StepKind::Edit,
            },
            subject: files.first().map_or("make", |(path, _)| path).into(),
            status,
            files: files.iter().map(file).collect(),
            result,
            helper: None,
            tool: None,
            brief: None,
            about: None,
            mcp: None,
        })
    };
    let starts = |id| step(id, StepStatus::Running, &[], vec![]);
    let picture = Block::Image {
        mime: "image/png".into(),
        data: Data::Base64("aGk=".into()),
        name: None,
        looks: Looks::default(),
    };
    let over = || EventKind::turn_finished(TurnEnd::Finished, Usage::default());
    let question = id(1);
    let turns = [
        vec![
            meh_testing::created_event("Fix the login page", id(1)),
            asks(1, "Fix the login page"),
            EventKind::TurnStarted,
            says(2, "Looking at it."),
            starts("a"),
            step("a", StepStatus::Failed, &[], text("make: no rule")),
            step("b", StepStatus::Done, &[("login.rs", 3)], text("ok")),
            says(3, "Here's what I'd do."),
            EventKind::Asked {
                id: question,
                question: "Which way?".into(),
                choices: vec!["This".into(), "That".into()],
                pick: Some(0),
                blocks: true,
                offer: None,
            },
            EventKind::Answered {
                id: question,
                answer: "This".into(),
                device: id(1),
                queued: false,
                from: None,
            },
            step(
                "c",
                StepStatus::Done,
                &[("login.rs", 2), ("page.rs", 1)],
                text("ok"),
            ),
            starts("d"),
            step("d", StepStatus::Done, &[], vec![picture]),
            step(
                "d2",
                StepStatus::Done,
                &[],
                vec![Block::ResourceLink {
                    uri: "file:///home/you/.meh/accounts/antigravity/output.txt".into(),
                    name: "mcp_tool_output".into(),
                    mime: Some("text/plain".into()),
                    bytes: Some(4096),
                    resource: None,
                }],
            ),
            says(4, "Nearly there."),
            starts("e"),
            step("e", StepStatus::Failed, &[], text("Exit code 1\n2 failed")),
            says(5, "It's fixed."),
            over(),
        ],
        vec![
            asks(6, "Now the tests"),
            EventKind::TurnStarted,
            says(7, "Running them."),
            starts("f"),
            step(
                "f",
                StepStatus::Done,
                &[],
                text("test result: ok. 4 passed; 0 failed"),
            ),
            says(8, "They pass."),
            over(),
        ],
        vec![asks(9, "And the docs"), EventKind::TurnStarted, starts("g")],
    ];
    let mut seq = 0;
    let mut event = |kind| {
        seq += 1;
        Event {
            seq,
            at_ms: seq * 60_000,
            kind,
        }
    };
    let turns = turns.into_iter();
    let turn = |kinds: Vec<EventKind>| kinds.into_iter().map(&mut event).collect();
    turns.map(turn).collect()
}

fn outlined() -> Vec<Event> {
    let is_over = |turn: &Vec<Event>| {
        let last = turn.last().map(|event| &event.kind);
        matches!(last, Some(EventKind::TurnFinished { .. }))
    };
    let turns = told().into_iter();
    let turn = |turn| if is_over(&turn) { outline(turn) } else { turn };
    turns.flat_map(turn).collect()
}

fn hosts() -> Vec<Host> {
    let host = |platform| Host {
        platform,
        runs_pages: true,
    };
    [Platform::Desktop, Platform::Mobile].map(host).into()
}

fn held() -> Vec<Held> {
    let device = || "desk".to_owned();
    vec![
        Held::Away { device: device() },
        Held::Limit {
            device: device(),
            most: 1,
            ahead: 1,
        },
        Held::AgentOff {
            words: "Codex was removed".to_owned(),
            undone_with: Some("Add back"),
        },
    ]
}

fn permission_rows() -> Vec<PermissionRow> {
    let row = PermissionRow {
        id: id(1),
        stage: PermissionStage::Waiting,
        title: "Add Postgres from acme/tools?".into(),
        says: "Claude needs your permission".into(),
        trouble: Some("GitHub didn't answer, so nothing was added.".into()),
        where_to_answer: None,
        can_review: true,
        can_decline: true,
        target_artifact: None,
    };
    let elsewhere = PermissionRow {
        trouble: None,
        where_to_answer: Some("Review it in the desktop app.".into()),
        can_review: false,
        ..row.clone()
    };
    vec![row, elsewhere]
}

fn names() -> Names {
    let profile = ProfileName {
        agent: "Claude".into(),
        name: "Work".into(),
        has_key: false,
    };
    Names {
        devices: [(id(1), "desk".to_owned())].into(),
        profiles: [(id(1), profile)].into(),
        models: [(id(1), [("opus".to_owned(), "Opus".to_owned())].into())].into(),
        artifacts: Default::default(),
        threads: [(id(2), "Fix the race".to_owned())].into(),
    }
}

fn tells() -> String {
    let thread = id(1);
    let (host, names) = (&hosts()[0], &names());
    let (events, now, made) = (&outlined(), subthreads_now(), made());
    let (summary, live, held) = (&on_page()[1], every_live(), held());
    let subthreads = &BTreeMap::from([(id(2), now[0].clone())]);
    let step = events.iter().find_map(|event| match &event.kind {
        EventKind::Step(step) => Some(step),
        _ => None,
    });
    let place = Place {
        key: "1".into(),
        offset: 0.,
    };
    let content = [Block::text("text")];
    let row = Row {
        id: id(1),
        at_ms: 1,
        queued: false,
        starts: false,
        goes_back: true,
        busy: false,
        waits_for: None,
        handed_to: Some("text".into()),
        is_only_here: true,
        not_sent: Some("text".into()),
        held: true,
        from: Some(Sender {
            thread,
            title: "text".into(),
        }),
        artifact: None,
        reply_to: None,
        version: 1,
    };
    let (row, content) = (&row, &content[..]);
    let messages = &[Item { row, content }];
    let absent = Absent {
        name: "text".into(),
        why: Why::Offline,
        since_ms: Some(1),
    };
    let printed = Printed::new(None, "text", "text", Some(1));
    let progress = WorkflowProgress::new(samples::workflow());
    let permissions = permission_rows();
    let automation_findings = [AutomationFindingRow {
        id: id(1),
        automation_id: id(1),
        automation_name: "Sentry & PR check".into(),
        thread_id: Some(id(2)),
        is_error: false,
        status_label: "Reported".into(),
        summary: "MEH-4182: IconLoader::finish panic on reconnect (14 events).".into(),
        at_ms: 1,
        is_paused: false,
        can_dismiss: true,
        can_manage: true,
    }];
    let (look, seq) = (&ThemePalette::of(Theme::System, true), 1);
    let every = [
        WebviewMessage::Start {
            token: "token",
            host,
            look,
            pace: 1.,
            names,
        },
        WebviewMessage::Load {
            thread,
            summary,
            events,
            place: Some(&place),
            sending: messages,
            pictures_here: &BTreeSet::from(["text".to_owned()]),
            widgets: &BTreeMap::new(),
            view: ConversationView::Summary,
        },
        WebviewMessage::ViewMode {
            view: ConversationView::Summary,
        },
        WebviewMessage::Media {
            file: "text",
            comes: &Comes::Here,
        },
        WebviewMessage::Only {
            thread,
            has_expired: false,
            at: BlockRef { seq, index: 0 },
            block: &content[0],
            path: None,
            beside: Some(&[BesideBlock {
                path: "21.jpg".to_owned(),
                at: BlockRef { seq, index: 1 },
            }]),
        },
        WebviewMessage::Gallery {
            thread,
            has_expired: false,
            pictures: &[GalleryEntry {
                at: BlockRef { seq, index: 0 },
                block: Block::Image {
                    mime: "image/png".into(),
                    data: Data::Base64("aGk=".into()),
                    name: Some("text".into()),
                    looks: Looks::default(),
                },
                path: None,
            }],
            at: 0,
        },
        WebviewMessage::ViewPictures {
            pictures: &[GalleryEntry {
                at: BlockRef { seq, index: 0 },
                block: Block::Image {
                    mime: "image/png".into(),
                    data: Data::Base64("aGk=".into()),
                    name: Some("text".into()),
                    looks: Looks::default(),
                },
                path: Some("text".into()),
            }],
            at: 0,
        },
        WebviewMessage::ShowAt { at: 0 },
        WebviewMessage::Append {
            event: &events[0],
            summary,
        },
        WebviewMessage::Older {
            events,
            widgets: &BTreeMap::new(),
            complete: false,
            range: None,
        },
        WebviewMessage::Widgets {
            widgets: &BTreeMap::new(),
            complete: false,
            range: None,
        },
        WebviewMessage::Turn {
            seq,
            events: Some(events),
        },
        WebviewMessage::Step {
            seq,
            step,
            widget: Some(&Widget {
                title: "MEH-1".into(),
                link: Some(WidgetLink {
                    label: "Open in Sentry".into(),
                    url: "https://sentry.io/issues/1".into(),
                }),
                blocks: vec![
                    WidgetBlock::Stats {
                        stats: vec![WidgetStat {
                            label: "Events".into(),
                            value: "42".into(),
                            detail: String::new(),
                            tone: Some(WidgetTone::Bad),
                        }],
                    },
                    WidgetBlock::Facts {
                        rows: vec![("Release".into(), "0.4.2".into())],
                        code: vec!["Release".into()],
                    },
                    WidgetBlock::Rows {
                        rows: vec![WidgetRow {
                            title: "GET /v2/threads".into(),
                            tone: Some(WidgetTone::Warn),
                            mono: true,
                            detail: "http.server".into(),
                            body: None,
                            indent: 1,
                            says: "120 ms".into(),
                            url: Some("https://sentry.io/traces/1".into()),
                        }],
                    },
                    WidgetBlock::Quiet {
                        text: "Last seen 2m ago".into(),
                    },
                ],
            }),
        },
        WebviewMessage::Live { live: &live[0] },
        WebviewMessage::Printed {
            task: "text",
            printed: &printed,
        },
        WebviewMessage::Workflow {
            task: "text",
            progress: &progress,
        },
        WebviewMessage::Summary { summary },
        WebviewMessage::Sending { messages },
        WebviewMessage::Made {
            thread,
            made: &made,
        },
        WebviewMessage::Subthreads {
            thread,
            now: subthreads,
        },
        WebviewMessage::Absent {
            thread,
            absent: Some(&absent),
        },
        WebviewMessage::Held {
            thread,
            held: held.first(),
        },
        WebviewMessage::Permissions {
            thread,
            rows: &permissions,
        },
        WebviewMessage::AwaitedSignIns {
            thread,
            rows: &[crate::permissions::AwaitedSignInRow {
                id: meh_link::shared::ToolOwner::Connector(id(1)),
                name: "Fal".into(),
                title: "Sign in to Fal".into(),
                says: "mcp.fal.ai · Only in meh".into(),
                kind: crate::permissions::AwaitedSignInKind::SignIn,
                button: "Sign in".into(),
                in_progress: None,
                can_act: true,
                elsewhere: None,
            }],
        },
        WebviewMessage::AutomationFindings {
            thread,
            rows: &automation_findings,
        },
        WebviewMessage::Look { look },
        WebviewMessage::Names { names },
        WebviewMessage::Computer {
            name: Some("desk"),
            is_offline: true,
            local_host: Some("desk.meh.localhost"),
            opens_ports: true,
        },
        WebviewMessage::Inset {
            bottom: 8.,
            joined: true,
        },
        WebviewMessage::Strip { on: true },
        WebviewMessage::Refreshed,
        WebviewMessage::Screens {
            thread: id(1),
            open: &[ScreenRef {
                by: "text".into(),
                id: "text".into(),
            }],
        },
        WebviewMessage::Choose { number: Some(1) },
        WebviewMessage::Answering {
            answer: Some(&Answering {
                question: id(1),
                text: "text".into(),
                waits: Some("text".into()),
            }),
        },
        WebviewMessage::Reply { text: "text" },
        WebviewMessage::Find {
            seq,
            words: &["text".into()],
        },
        WebviewMessage::OpenFind,
        WebviewMessage::FindWords {
            words: Some("text"),
        },
        WebviewMessage::FindStep { older: true },
        WebviewMessage::Matches {
            words: "text",
            after: 0,
            matches: &[Matches { seq, count: 2 }],
            through: seq,
            is_cut: true,
            note: Some("text"),
        },
        WebviewMessage::Settled {
            about: About::Message,
            message: Some(id(1)),
            ended: Ended::Taken,
        },
        WebviewMessage::Latest,
        WebviewMessage::CopyMessage,
        WebviewMessage::ReplyToMessage,
        WebviewMessage::Dismiss,
        WebviewMessage::SecretTold {
            request: id(1),
            error: Some("text".into()),
        },
        WebviewMessage::Frame {
            id: 1,
            address: Some("text"),
        },
        WebviewMessage::AppReply {
            id: 1,
            reply: &AppReply::Result(Value::Null),
        },
    ];
    let written = WebviewMessage::inline(&Config::new());
    assert_eq!(every.len(), split(&written, " | ").len(), "one of each");
    listed("tells", &every)
}

fn samples() -> String {
    let told: Vec<_> = told().into_iter().flatten().map(Event::brief).collect();
    [
        "import type { Event, Held, Host, Live, Made, Printed, PullRequest, PullRequestDrawn, SubthreadNow, Summary, Tell, PageEvent } from \"../src/proto.ts\";\n"
            .to_owned(),
        listed("events", &events()),
        listed("told", &told),
        listed("outlined", &outlined()),
        listed("live", &full_and_not(every_live())),
        listed("summaries", &on_page()),
        listed("made", &made()),
        pulls(),
        prints(),
        listed("subthreads", &subthreads_now()),
        listed("hosts", &hosts()),
        listed("held", &held()),
        tells(),
        views(),
    ]
    .concat()
}

fn views() -> String {
    let files = PageFiles {
        html: "%HTML%".into(),
        code: "%CODE%".into(),
    };
    let looks = [true, false].map(|is_dark| ThemePalette::of(Theme::System, is_dark));
    let options = looks.map(|look| (look.page_theme(), look.page_style()));
    let mut documents = json!(options.each_ref().map(|(theme, style)| {
        let document = files.document(&DocumentOptions {
            head: "%HEAD%<script>%BRIDGE%</script>",
            theme: *theme,
            platform: meh_proto::ui::html_page::Platform::Desktop,
            style,
            state: Some(&json!("%STATE%")),
        });
        json!([theme, {"policy": document.policy, "html": document.html}])
    }));
    documents.sort_all_objects();
    let themes = options.map(|(theme, style)| PageEvent::ThemeChanged { theme, style });
    format!(
        "\nexport const documents = new Map<string, {{ policy: string; html: string }}>({documents});\n{}",
        listed("themes", &themes),
    )
}

fn types() -> String {
    Types::new()
        .with::<EventKind>()
        .with::<PrCardView>()
        .with::<WebviewCall>()
        .with::<WebviewMessage<'static>>()
        .with::<FrameCommand<'static>>()
        .with::<FrameEvent>()
        .with::<PageEvent>()
        .with::<PageRequest>()
        .written()
}

fn column_for_the_page() -> String {
    let sizes = |Column { margin, padding }: Column| {
        format!("--margin: {margin}px; --padding: {padding}px;")
    };
    format!(
        ":root {{ --reading: {}px; --box-inset: {}px; --related-gap: {}px; --group-gap: {}px; {} }}\n@media (max-width: {}px) {{ :root {{ {} }} }}\n",
        Column::READING,
        Column::BOX_INSET,
        Column::RELATED_GAP,
        Column::GROUP_GAP,
        sizes(Column::WIDE),
        Column::NARROW_UP_TO,
        sizes(Column::NARROW),
    )
}

fn column_for_swift() -> String {
    let made = |Column { margin, padding }: Column| {
        format!("Column(margin: {margin}, padding: {padding})")
    };
    format!(
        "import CoreGraphics

struct Column: Equatable, Sendable {{
    static let reading: CGFloat = {}
    static let narrow = {}
    static let wide = {}

    let margin: CGFloat
    let padding: CGFloat

    static func within(_ width: CGFloat) -> Column {{ width <= {} ? narrow : wide }}

    var bottomGap: CGFloat {{ margin - padding }}
}}
",
        Column::READING,
        made(Column::NARROW),
        made(Column::WIDE),
        Column::NARROW_UP_TO,
    )
}

fn column_for_kotlin() -> String {
    let made =
        |Column { margin, padding }: Column| format!("ReadingColumn({margin}.dp, {padding}.dp)");
    format!(
        "import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

data class ReadingColumn(val margin: Dp, val padding: Dp) {{
    val bottomGap get() = margin - padding

    companion object {{
        val reading = {}.dp
        val narrow = {}
        val wide = {}

        fun within(width: Dp) = if (width <= {}.dp) narrow else wide
    }}
}}
",
        Column::READING,
        made(Column::NARROW),
        made(Column::WIDE),
        Column::NARROW_UP_TO,
    )
}

fn corners_for_the_page() -> String {
    let of = |on: &str, corners: Corners, bubble: Bubble| {
        let Corners {
            small: _,
            control,
            card,
            popup,
            frame,
        } = corners;
        let Bubble { corner, side, over } = bubble;
        format!(
            "{on} {{ --corner-control: {control}px; --corner-card: {card}px; --corner-popup: {popup}px; --corner-frame: {frame}px; --bubble-corner: {corner}px; --bubble-side: {side}px; --bubble-over: {over}px; }}\n"
        )
    };
    of(":root", Corners::DESKTOP, Bubble::DESKTOP)
        + &of(
            ":root[data-platform=\"mobile\"]",
            Corners::PHONE,
            Bubble::PHONE,
        )
}

fn tokens_for_extensions() -> String {
    let desktop = Corners::DESKTOP;
    let phone = Corners::PHONE;
    format!(
        ":root {{ \
            --meh-radius-control: {}px; \
            --meh-radius-card: {}px; \
            --meh-radius-popup: {}px; \
            --meh-radius-frame: {}px; \
            --meh-size-title: 22px; \
            --meh-size-heading: 18px; \
            --meh-size-body: 15px; \
            --meh-size-control: 14px; \
            --meh-size-note: 12px; \
            --meh-size-code: 14px; \
            --meh-control-height: 28px; \
            --meh-duration-quick: 120ms; \
            --meh-duration-usual: 200ms; \
            --meh-duration-slow: 480ms; \
            --meh-easing: cubic-bezier(.2, .8, .2, 1); \
        }}\n\
        :root[data-platform=\"mobile\"] {{ \
            --meh-radius-control: {}px; \
            --meh-radius-card: {}px; \
            --meh-radius-popup: {}px; \
            --meh-radius-frame: {}px; \
            --meh-control-height: 44px; \
        }}\n\
        @media (prefers-reduced-motion: reduce) {{ \
            :root {{ \
                --meh-duration-quick: 0ms; \
                --meh-duration-usual: 0ms; \
                --meh-duration-slow: 0ms; \
            }} \
        }}\n",
        desktop.control,
        desktop.card,
        desktop.popup,
        desktop.frame,
        phone.control,
        phone.card,
        phone.popup,
        phone.frame,
    )
}

fn corners_for_swift() -> String {
    let Corners {
        small,
        control,
        card,
        popup,
        frame,
    } = Corners::PHONE;
    let Bubble { corner, side, over } = Bubble::PHONE;
    format!(
        "import CoreGraphics

enum Rounded {{
    static let small: CGFloat = {small}
    static let control: CGFloat = {control}
    static let card: CGFloat = {card}
    static let popup: CGFloat = {popup}
    static let frame: CGFloat = {frame}
}}

enum Bubble {{
    static let corner: CGFloat = {corner}
    static let side: CGFloat = {side}
    static let over: CGFloat = {over}
}}
"
    )
}

fn corners_for_kotlin() -> String {
    let Corners {
        small,
        control,
        card,
        popup,
        frame: _,
    } = Corners::PHONE;
    let Bubble { corner, side, over } = Bubble::PHONE;
    format!(
        "import androidx.compose.ui.unit.dp

object Rounded {{
    val small = {small}.dp
    val control = {control}.dp
    val card = {card}.dp
    val popup = {popup}.dp
}}

object Bubble {{
    val corner = {corner}.dp
    val side = {side}.dp
    val over = {over}.dp
}}
"
    )
}

type NamedSizes = Vec<(&'static str, f32)>;

fn phone_sizes() -> (NamedSizes, NamedSizes) {
    let TextSizes {
        title,
        dialog_title,
        body,
        control,
        label,
        note,
        fine,
    } = TextSizes::PHONE;
    let PhoneTextSizes {
        name,
        name_by_camera: _,
        bar_title,
        thread_title,
        greeting,
    } = PhoneTextSizes::USUAL;
    let PhoneSizes {
        row,
        thread,
        needs_you_thread,
        project,
        between_threads,
        above_project,
        above_section,
        project_tile,
        bar,
        icon,
        icon_alone,
        mark_column,
    } = PhoneSizes::USUAL;
    let text = vec![
        ("title", title),
        ("dialogTitle", dialog_title),
        ("body", body),
        ("control", control),
        ("label", label),
        ("note", note),
        ("fine", fine),
        ("name", name),
        ("barTitle", bar_title),
        ("threadTitle", thread_title),
        ("greeting", greeting),
    ];
    let lengths = vec![
        ("row", row),
        ("thread", thread),
        ("needsYouThread", needs_you_thread),
        ("project", project),
        ("betweenThreads", between_threads),
        ("aboveProject", above_project),
        ("aboveSection", above_section),
        ("projectTile", project_tile),
        ("bar", bar),
        ("icon", icon),
        ("iconAlone", icon_alone),
        ("markColumn", mark_column),
    ];
    (text, lengths)
}

fn sizes_for_swift() -> String {
    let (text, lengths) = phone_sizes();
    let entries: String = text
        .into_iter()
        .chain([("nameByCamera", PhoneTextSizes::USUAL.name_by_camera)])
        .chain(lengths)
        .map(|(name, size)| format!("    static let {name}: CGFloat = {size}\n"))
        .collect();
    format!("import CoreGraphics\n\nenum Size {{\n{entries}}}\n")
}

fn sizes_for_kotlin() -> String {
    let (text, lengths) = phone_sizes();
    let entries: String = text
        .into_iter()
        .map(|(name, size)| format!("    val {name} = {size}.sp\n"))
        .chain(
            lengths
                .into_iter()
                .map(|(name, size)| format!("    val {name} = {size}.dp\n")),
        )
        .collect();
    format!(
        "import androidx.compose.ui.unit.dp\nimport androidx.compose.ui.unit.sp\n\nobject Size {{\n{entries}}}\n"
    )
}

fn icons_for_swift() -> String {
    let entries: String = icons::SHARED
        .iter()
        .map(|(name, icon)| format!("    static let {} = \"{icon}\"\n", themes::camel_case(name)))
        .collect();
    format!("enum Icons {{\n{entries}}}\n")
}

fn icons_for_kotlin() -> String {
    let entries: String = icons::SHARED
        .iter()
        .map(|(name, icon)| format!("    const val {} = \"{icon}\"\n", themes::camel_case(name)))
        .collect();
    format!("object Icons {{\n{entries}}}\n")
}

fn kotlin_is_up_to_date(file: &str, content: &str) {
    generated_file_is_current(
        &format!("../../android/app/src/main/java/tools/meh/phone/{file}"),
        &format!("package tools.meh.phone\n\n{content}"),
    );
}

#[test]
fn the_page_has_these_types() {
    generated_file_is_current(TYPES, &types());
}

fn for_an_extension() -> String {
    let all = Types::new().with::<ThreadActivities>();
    let mut all = all.with::<ThreadDetails>().with::<ActionResult>();
    let in_the_other_file = ["SubthreadState", "FileChange"];
    for name in in_the_other_file {
        all.bodies.remove(name).unwrap();
    }
    let its_names = [
        ("SubthreadState", "State"),
        ("FileChange", "Change"),
        ("PrState", "PullRequestState"),
    ];
    let its_own = its_names
        .iter()
        .fold(all.written(), |text, (name, its)| text.replace(name, its));
    let lines = its_own.lines().filter(|line| !line.is_empty());
    let lines = lines.map(|line| format!("  {line}\n")).collect::<String>();
    format!("declare module \"meh\" {{\n{lines}}}\n")
}

#[test]
fn api_17_has_these_values_and_a_page_with_it_never_gets_others() {
    let config = Config::new();
    let values = [
        ("state", State::inline(&config)),
        ("needs", Needs::inline(&config)),
        ("state of a group", RunState::inline(&config)),
        ("kind", StepKind::inline(&config)),
        ("state of an interval", IntervalState::inline(&config)),
        ("status of a plan", PagePlanStatus::inline(&config)),
        ("state of a pull request", PrState::inline(&config)),
        ("status", MergeStatus::inline(&config)),
        ("waiting_on", names_of(&WaitingOn::inline(&config), "kind")),
        ("result", names_of(&ActionResult::inline(&config), "status")),
    ];
    let values = values.map(|(name, all)| (name, all.replace(['"', '|'], "")));
    let values =
        values.map(|(name, all)| (name, all.split_whitespace().collect::<Vec<_>>().join(" ")));
    let expected = [
        ("state", "needs_you failed unread working later quiet"),
        ("needs", "answer sign_in message"),
        ("state of a group", "running done failed"),
        ("kind", "read edit run search other"),
        ("state of an interval", "working asking"),
        ("status of a plan", "pending in_progress done"),
        ("state of a pull request", "draft open merged closed"),
        (
            "status",
            "conflicts checks_failed changes_requested dequeued draft checks_running in_review blocked \
             open auto_merge queued ready behind merged closed",
        ),
        (
            "waiting_on",
            "threads checks review queue usage_limit interruption other",
        ),
        ("result", "done changed refused unknown"),
    ];
    let values: Vec<_> = values.iter().map(|(name, all)| (*name, &**all)).collect();
    assert_eq!(
        values, expected,
        "a page gets only the values its api has: have the gateway turn a new one into the closest of these"
    );
}

fn names_of(union: &str, tag: &str) -> String {
    let kinds = split(union, " | ").into_iter().map(|kind| {
        let its = kind.split_once(&format!("\"{tag}\": ")).unwrap().1;
        its.split([',', ' ']).next().unwrap()
    });
    kinds.collect::<Vec<_>>().join(" ")
}

#[test]
fn an_extension_has_these_types_of_thread_activity() {
    generated_file_is_current(FOR_AN_EXTENSION, &for_an_extension());
}

#[test]
fn a_page_of_an_extension_has_the_limits_of_the_gateway() {
    let limits = format!(
        "export const MAX_MESSAGE_BYTES = {MAX_MESSAGE_BYTES};\nexport const MAX_STATE_BYTES = {MAX_STATE_BYTES};\nexport const MAX_FRAME_MESSAGE_BYTES = {MAX_ARTIFACT_BRIDGE_BYTES};\n"
    );
    generated_file_is_current(LIMITS_OF_A_PAGE, &limits);
}

#[test]
fn the_page_draws_a_pull_request_as_the_apps_do() {
    generated_file_is_current(STATUSES, &statuses());
    generated_file_is_current(PR_STATUS_FOR_EXTENSIONS, &pr_status_for_extensions());
}

#[test]
fn the_page_clears_live_status_as_rust_does() {
    generated_file_is_current(LIVE_STATUS, &live_status());
}

#[test]
fn the_page_checks_its_types_against_what_rust_sends() {
    generated_file_is_current(SAMPLES, &samples());
}

#[test]
fn every_app_lines_up_with_the_pages_column() {
    generated_file_is_current(COLUMN_FOR_THE_PAGE, &column_for_the_page());
    generated_file_is_current(COLUMN_FOR_SWIFT, &column_for_swift());
    kotlin_is_up_to_date("Column.kt", &column_for_kotlin());
}

#[test]
fn the_page_and_the_mobile_apps_are_as_round() {
    generated_file_is_current(CORNERS_FOR_THE_PAGE, &corners_for_the_page());
    generated_file_is_current(TOKENS_FOR_EXTENSIONS, &tokens_for_extensions());
    generated_file_is_current(CORNERS_FOR_SWIFT, &corners_for_swift());
    kotlin_is_up_to_date("CornerRadius.kt", &corners_for_kotlin());
}

#[test]
fn the_mobile_apps_have_the_sizes_of_rust() {
    generated_file_is_current(SIZES_FOR_SWIFT, &sizes_for_swift());
    kotlin_is_up_to_date("Sizes.kt", &sizes_for_kotlin());
}

#[test]
fn every_app_uses_the_same_icons() {
    generated_file_is_current(ICONS_FOR_SWIFT, &icons_for_swift());
    kotlin_is_up_to_date("Icons.kt", &icons_for_kotlin());
}
