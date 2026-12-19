use meh_link::{
    api::members::{Answer, Question},
    concern::Concern,
    pairing::DeviceKind,
    shared::State,
};
use meh_proto::id::DeviceId;
use std::collections::BTreeSet;

fn answers(about: Concern) -> Vec<Answer> {
    match about {
        Concern::Joined => vec![Answer::Remove, Answer::Settle],
        Concern::CopiedKey => vec![Answer::Settle, Answer::Suspend],
        Concern::Outdated => vec![Answer::Update],
        Concern::Unknown => vec![Answer::Suspend],
    }
}

pub fn questions(settings: &State) -> Vec<Question> {
    let devices = settings.devices.iter();
    let open = devices.filter(|(_, device)| device.suspended.is_none());
    let mut all: Vec<_> = open
        .flat_map(|(id, device)| {
            device.concerns.iter().map(|(about, since_ms)| Question {
                device: *id,
                about: *about,
                since_ms: *since_ms,
                answers: answers(*about),
            })
        })
        .collect();
    all.sort_by_key(|question| question.since_ms);
    all
}

pub fn may_answer(settings: &State) -> BTreeSet<DeviceId> {
    let may = settings.devices.iter().filter(|(_, device)| {
        device.kind == DeviceKind::App && device.concerns.is_empty() && device.suspended.is_none()
    });
    may.map(|(id, _)| *id).collect()
}
