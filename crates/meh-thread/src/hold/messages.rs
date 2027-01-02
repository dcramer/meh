use meh_proto::{
    event::{EventKind, Sender},
    formatting,
    thread::WaitsForYou,
};

pub fn waits_for_you(why: WaitsForYou) -> String {
    let what = match why {
        WaitsForYou::OutOfTurns => "Reached the limit for automatic turns.".to_owned(),
        WaitsForYou::YouStoppedIt => "You stopped this thread.".to_owned(),
        WaitsForYou::AThreadStoppedIt => "Another thread stopped this one.".to_owned(),
        WaitsForYou::Failed => "This thread failed.".to_owned(),
        WaitsForYou::CutOff => "This thread was interrupted repeatedly.".to_owned(),
        WaitsForYou::NoRoom => "The disk was full.".to_owned(),
        WaitsForYou::Archived => "This thread was archived.".to_owned(),
        WaitsForYou::AgentOff => "This thread's agent was removed.".to_owned(),
        WaitsForYou::Unknown => "This thread was paused.".to_owned(),
    };
    format!("{what} Send a message to continue.")
}

pub fn now_waits_for_you<'a>(
    why: WaitsForYou,
    news: impl Iterator<Item = &'a str>,
    senders: impl Iterator<Item = &'a Sender>,
) -> [EventKind; 2] {
    let mut said: Vec<_> = news.map(str::to_owned).collect();
    let mut names = vec![];
    for sender in senders {
        let name = format!("\"{}\"", sender.title);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    said.extend(
        (!names.is_empty())
            .then(|| format!("{} sent a message to this thread.", formatting::all(&names))),
    );
    let text = waits_for_you(why);
    said.push(text.clone());
    let unread = EventKind::Unread {
        unread: true,
        because: Some(said.join(" ")),
    };
    let waits_for_you = true;
    [
        unread,
        EventKind::Note {
            text,
            waits_for_you,
            permission: None,
        },
    ]
}
