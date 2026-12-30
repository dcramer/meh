use meh_proto::{
    event::{Event, EventKind},
    id::{DeviceId, MessageId},
};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientCursor {
    pub upto: u64,
    pub messages: BTreeSet<MessageId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaleReason {
    Archived,
    MovedOn,
    Asked,
}

pub fn check_stale<'a>(
    since: impl IntoIterator<Item = &'a Event>,
    writer: DeviceId,
    saw: &BTreeSet<MessageId>,
    still_asks: impl Fn(&EventKind) -> bool,
) -> Option<StaleReason> {
    let (mut archived, mut moved_on, mut asked) = (false, false, false);
    for event in since {
        match &event.kind {
            EventKind::Archived { .. } => archived = true,
            EventKind::Restored => archived = false,
            EventKind::UserMessage { id, device, .. } if !saw.contains(id) => {
                moved_on |= device.is_some_and(|device| device != writer);
            }
            kind => asked |= still_asks(kind),
        }
    }
    let each = [
        (archived, StaleReason::Archived),
        (moved_on, StaleReason::MovedOn),
        (asked, StaleReason::Asked),
    ];
    let mut why = each.into_iter().filter(|(is_so, _)| *is_so);
    why.next().map(|(_, why)| why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{content::Block, event::Archived, id::QuestionId};

    fn event(kind: EventKind) -> Event {
        let (seq, at_ms) = (5, 1);
        Event { seq, at_ms, kind }
    }

    fn said(device: Option<DeviceId>) -> Event {
        event(EventKind::UserMessage {
            id: MessageId::made_at(9),
            content: vec![Block::text("Another")],
            device,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        })
    }

    fn asked(id: QuestionId) -> Event {
        event(EventKind::Asked {
            id,
            question: "Which one?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        })
    }

    fn archived() -> Event {
        let why = Archived::Merged;
        event(EventKind::archived(why))
    }

    #[test]
    fn only_what_its_writer_couldnt_know_makes_it_too_late() {
        let (here, elsewhere) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let question = QuestionId::made_at(3);
        let late = |since: &[Event]| {
            let still_asks =
                |kind: &EventKind| matches!(kind, EventKind::Asked { id, .. } if *id == question);
            check_stale(since, here, &BTreeSet::new(), still_asks)
        };
        assert_eq!(late(&[]), None);
        assert_eq!(late(&[said(None)]), None, "a thread wrote that");
        assert_eq!(late(&[said(Some(here))]), None);
        assert_eq!(late(&[said(Some(elsewhere))]), Some(StaleReason::MovedOn));
        assert_eq!(late(&[asked(question)]), Some(StaleReason::Asked));
        assert_eq!(late(&[asked(QuestionId::made_at(4))]), None, "answered");
        assert_eq!(late(&[archived()]), Some(StaleReason::Archived));
        assert_eq!(late(&[archived(), event(EventKind::Restored)]), None);
        let it = BTreeSet::from([MessageId::made_at(9)]);
        let since = [said(Some(elsewhere))];
        let EventKind::UserMessage { id, .. } = since[0].kind else {
            unreachable!()
        };
        let nothing = |_: &EventKind| false;
        assert_eq!(
            check_stale(&since, here, &it, nothing),
            Some(StaleReason::MovedOn)
        );
        assert_eq!(
            check_stale(&since, here, &[id].into(), nothing),
            None,
            "it saw that"
        );
        let all = [asked(question), said(Some(elsewhere)), archived()];
        assert_eq!(late(&all), Some(StaleReason::Archived));
    }
}
