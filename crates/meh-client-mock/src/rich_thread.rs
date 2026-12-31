use super::{
    artifact,
    fixtures::{CHART_SVG, MINUTE},
    folder, screen,
};
use meh_proto::{
    content::{Block, Data, Looks},
    event::{EventKind, Step, StepKind, StepStatus, TurnEnd, Usage},
    id::{ArtifactId, DeviceId, MessageId},
};

pub const TITLE: &str = "Renew sessions before they end";

const DRAWING: &str = r"<style>
body{margin:0;padding:24px;font:15px system-ui;display:flex;flex-direction:column;gap:10px}
p{margin:0;padding:12px 14px;border-radius:14px;background:color-mix(in srgb,currentColor 9%,transparent)}
small{display:block;opacity:.7;margin-top:2px}
</style>
<p>A request comes in<small>with a session that ends in 4 minutes</small></p>
<p>Less than 5 minutes left?<small>RENEW_WITHIN</small></p>
<p>Ask for a new one<small>refresh(session)</small></p>
<p>Carry on, signed in</p>";
const ENDED: &str = "When,Left,Signed out\n09:12,4 min,yes\n09:40,2 min,yes\n11:03,31 min,no\n";
const NOTES: &str = "# Sessions\n\nThey last an hour, and nothing renews them.\n";

fn resource(name: &str, mime: &str, text: &str) -> Block {
    Block::Resource {
        uri: format!("meh://shown/{}", name.replace(' ', "%20")),
        mime: mime.to_owned(),
        data: Data::Text(text.to_owned()),
        looks: Looks::default(),
        card: None,
    }
}

fn drawing(name: &str) -> Block {
    resource(name, "text/html", DRAWING)
}

fn picture(name: &str) -> Block {
    resource(name, "image/svg+xml", CHART_SVG)
}

fn link(name: &str, url: &str) -> Block {
    Block::ResourceLink {
        uri: url.to_owned(),
        name: name.to_owned(),
        mime: None,
        bytes: None,
        resource: None,
    }
}

fn turns() -> Vec<(&'static str, Vec<Block>, &'static str)> {
    let cases = (1..=12).map(|at| picture(&format!("case-{at}.png")));
    vec![
        (
            "People are signed out in the middle of their work. Where do we keep a session?",
            vec![
                drawing("Where sessions are kept"),
                resource("notes.md", "text/markdown", NOTES),
                link("", "https://acme.dev/docs/sessions"),
            ],
            "In a cookie, and nothing renews it. I drew where it goes.",
        ),
        (
            "Try each case.",
            cases.collect(),
            "Twelve cases, and four of them sign people out.",
        ),
        (
            "Renew it before it ends.",
            vec![
                resource("Slow requests", "text/csv", ENDED),
                picture("login-before.png"),
                picture("login-after.png"),
                link("Sign in", "http://localhost:4321/login"),
                resource("Sessions that ended early", "text/csv", ENDED),
                picture("signed-out-before.png"),
                drawing("How a session is renewed"),
            ],
            "A session is renewed once less than 5 minutes are left.",
        ),
    ]
}

pub fn events(app: DeviceId, artifact: ArtifactId, start_ms: u64) -> Vec<(u64, EventKind)> {
    let mut all = vec![];
    for (turn, (asks, shows, says)) in (0..).zip(turns()) {
        let at = start_ms + turn * 10 * MINUTE;
        let mut then = |minutes: u64, kind| all.push((at + minutes * MINUTE, kind));
        then(
            0,
            EventKind::UserMessage {
                id: MessageId::made_at(at),
                content: vec![Block::text(asks)],
                device: Some(app),
                queued: false,
                from: None,
                artifact: None,
                reply_to: None,
            },
        );
        then(0, EventKind::TurnStarted);
        if turn == 2 {
            then(1, screen::preview());
            let edit = Step {
                id: "step-renew".into(),
                kind: StepKind::Edit,
                subject: folder::SESSION.into(),
                status: StepStatus::Done,
                files: vec![],
                result: vec![],
                helper: None,
                tool: None,
                brief: None,
                about: None,
                mcp: None,
            };
            then(1, EventKind::Step(edit));
        }
        if turn == 0 {
            then(1, artifact::created(artifact));
        }
        for block in shows {
            let (content, by) = (vec![block], "show".to_owned());
            then(
                2,
                EventKind::Shown {
                    content,
                    by,
                    title: None,
                },
            );
        }
        then(
            4,
            EventKind::AgentMessage {
                id: MessageId::made_at(at + 4 * MINUTE),
                content: vec![Block::text(says)],
            },
        );
        then(
            4,
            EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
        );
    }
    all
}
