use super::{needs, text, thread};
use crate::*;
use meh_proto::{pr::display::Tone, thread::State};

fn proof() -> Vec<Proof> {
    let marks = [ProofMark::Added, ProofMark::Removed, ProofMark::Same];
    vec![Proof {
        name: text("run.sh"),
        word: text("Changed"),
        text: marks
            .map(|mark| ProofLine {
                mark,
                text: text("echo"),
            })
            .into(),
    }]
}

pub fn todos() -> Vec<Todo> {
    let least = Todo {
        key: text("joined"),
        words: text("studio joined"),
        icon: text("monitor"),
        is_warning: false,
        sign_in: None,
        in_browser: false,
        can_wait: false,
        actions: vec![],
        open_devices: false,
        proof: vec![],
    };
    let most = Todo {
        is_warning: true,
        sign_in: Some(text("profile")),
        in_browser: true,
        can_wait: true,
        actions: needs().remove(1).actions,
        open_devices: true,
        proof: proof(),
        ..least.clone()
    };
    vec![least, most]
}

pub fn notifications() -> Vec<NotificationLine> {
    let least = NotificationLine {
        id: text("1"),
        thread: None,
        title: text("Port the parser"),
        version: None,
        logo: None,
        within: None,
        words: None,
        detail: String::new(),
        icon: text("circle-check"),
        tone: None,
        age: text("3m"),
        state: State::Quiet,
        can_read: false,
        can_put_back: false,
        can_restore: false,
        is_unread: false,
        takes_a_click: false,
        security: None,
        aloud: text("Port the parser"),
    };
    let most = NotificationLine {
        thread: Some(thread()),
        version: Some(text("2.2.0")),
        logo: Some(text("agent-acme")),
        within: Some(text("calc")),
        words: Some(text("Done")),
        tone: Some(Tone::Merged),
        state: State::Unread,
        can_read: true,
        can_put_back: true,
        can_restore: true,
        is_unread: true,
        takes_a_click: true,
        security: Some(SecurityEntry {
            summary: Some(text("studio")),
            thread: Some(thread()),
            proof: proof(),
            has_more: true,
        }),
        ..least.clone()
    };
    let folded = NotificationLine {
        security: Some(SecurityEntry {
            summary: None,
            thread: None,
            proof: vec![],
            has_more: false,
        }),
        ..least.clone()
    };
    vec![least, most, folded]
}

pub fn history() -> NotificationHistory {
    NotificationHistory {
        is_security: false,
        days: vec![NotificationDay {
            name: text("Today"),
            lines: notifications(),
        }],
        complete: true,
        can_clear: true,
        ends_with: Some(text("Nothing older.")),
    }
}

pub fn updates() -> Vec<UpdateLine> {
    let stages = [
        (UpdateStage::Waiting, None),
        (UpdateStage::Going, Some(0.25)),
        (UpdateStage::Done, None),
    ];
    let updates = stages.map(|(stage, share)| UpdateLine {
        key: text("app"),
        logo: text("monitor"),
        name: text("studio"),
        version: share.map(|_| text("0.5.0")),
        status: text("Updating"),
        aloud: text("studio, Updating"),
        stage,
        share,
    });
    updates.into()
}

pub fn automation_findings() -> Vec<AutomationFindingLine> {
    let findings = [None, Some(thread())].map(|thread| AutomationFindingLine {
        id: super::THREAD.parse().unwrap(),
        automation_name: text("Nightly audit"),
        owner_name: text("calc"),
        thread,
        is_error: thread.is_some(),
        summary: text("One is out of date."),
        age: text("1h"),
        can_dismiss: thread.is_some(),
        aloud: text("Nightly audit, calc"),
    });
    findings.into()
}
