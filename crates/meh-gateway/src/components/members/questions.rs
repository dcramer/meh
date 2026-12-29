use meh_link::{
    api::members::{Answer, Question},
    concern::Concern,
    shared::State,
};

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
