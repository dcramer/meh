use meh_link::{
    api::members::{Answer, Question},
    shared::State,
    trust_alert::TrustAlert,
};

fn answers(about: TrustAlert) -> Vec<Answer> {
    match about {
        TrustAlert::Joined => vec![Answer::Remove, Answer::Settle],
        TrustAlert::CopiedKey => vec![Answer::Settle, Answer::Suspend],
        TrustAlert::Outdated => vec![Answer::Update],
        TrustAlert::Unknown => vec![Answer::Suspend],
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
