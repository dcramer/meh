use meh_proto::{
    event::{EventKind, Sender},
    formatting,
    thread::WaitsForYou,
};

pub fn waits_for_you(why: WaitsForYou) -> String {
    let what = match why {
        WaitsForYou::OutOfTurns => "It used up its turns without you".to_owned(),
        WaitsForYou::YouStoppedIt => "You stopped it".to_owned(),
        WaitsForYou::AThreadStoppedIt => "Another thread stopped it".to_owned(),
        WaitsForYou::Failed => "It couldn't go on before".to_owned(),
        WaitsForYou::CutOff => "It kept being cut off".to_owned(),
        WaitsForYou::NoRoom => "The disk was full".to_owned(),
        WaitsForYou::Archived => "It was archived".to_owned(),
        WaitsForYou::AgentOff => "Its agent was removed".to_owned(),
        WaitsForYou::Unknown => "It was held".to_owned(),
    };
    format!("{what}, so now it waits for you.")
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
    said.extend((!names.is_empty()).then(|| format!("{} wrote to it.", formatting::all(&names))));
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
