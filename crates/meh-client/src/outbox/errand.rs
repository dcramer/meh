use super::{NotSent, Owed, To, says};
use crate::link::Link;
use meh_link::{
    api::{ErrorCode, ThreadCommand},
    client::ClientError,
};
use meh_proto::{
    content::Block,
    event::{Event, EventKind},
    id::{DeviceId, MessageId, QuestionId, ThreadId},
};

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Arrived {
        as_written: bool,
    },
    NotSent(NotSent),
    Told {
        owed: Owed,
        refused: Option<(ThreadCommand, String)>,
    },
    Unsure,
}

#[derive(Debug)]
pub struct Errand {
    pub id: MessageId,
    pub(super) to: To,
    pub(super) content: Vec<Block>,
    pub(super) own: DeviceId,
    pub(super) written_ms: u64,
    pub(super) looks_first: bool,
    pub(super) owed: Option<Owed>,
    pub(super) is_left_over: bool,
    pub(super) is_there: bool,
    pub(super) question: Option<QuestionId>,
}

#[derive(Debug, PartialEq)]
pub(super) struct There {
    pub message: MessageId,
    pub as_written: bool,
}

#[derive(Default)]
pub(super) struct Since {
    archived: bool,
    asked: bool,
    moved_on: bool,
}

fn is_about_the_message(code: ErrorCode) -> bool {
    !matches!(
        code,
        ErrorCode::SignedOut
            | ErrorCode::NotPaired
            | ErrorCode::BadSignature
            | ErrorCode::Suspended
            | ErrorCode::NoThread
            | ErrorCode::UnknownRequest
            | ErrorCode::Moved
            | ErrorCode::TooOld
    )
}

pub(super) fn is_final(error: &ClientError) -> bool {
    match error {
        ClientError::Refused { code, .. } => code.is_certain() && is_about_the_message(*code),
        _ => false,
    }
}

impl From<ClientError> for Outcome {
    fn from(error: ClientError) -> Self {
        if is_final(&error) {
            Self::NotSent(NotSent::Refused(error.to_string()))
        } else {
            Self::Unsure
        }
    }
}

impl Errand {
    pub async fn run(self, link: Link) -> Outcome {
        if let Some(owed) = self.owed {
            return self.settle(owed, &link).await;
        }
        if self.looks_first {
            match self.look(&link).await {
                Ok(None) => {}
                Ok(Some(outcome)) => return outcome,
                Err(_) => return Outcome::Unsure,
            }
        }
        match self.send(&link).await {
            Ok(()) => Outcome::Arrived { as_written: true },
            Err(error) => error.into(),
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the outbox shows the message while it's sent"
    )]
    async fn send(self, link: &Link) -> Result<(), ClientError> {
        match self.to {
            To::Thread { thread, .. } => {
                let command = ThreadCommand::Send {
                    id: Some(self.id),
                    content: self.content,
                    from: None,
                };
                link.tell_thread(thread, command).await.map(drop)
            }
            To::NewThread(mut start) => {
                start.content = self.content;
                link.start_thread(*start).await.map(drop)
            }
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "what it changes was shown when the person changed it"
    )]
    async fn settle(self, owed: Owed, link: &Link) -> Outcome {
        let command = match owed {
            Owed::Archive => ThreadCommand::Archive {
                drop_folders: vec![],
            },
            Owed::Delete => ThreadCommand::Delete,
            Owed::Edit | Owed::Remove => {
                let message = match self.find(link, &mut Since::default()).await {
                    Ok(Some(There { message, .. })) => message,
                    Ok(None) => {
                        let refused = None;
                        return Outcome::Told { owed, refused };
                    }
                    Err(_) => return Outcome::Unsure,
                };
                if owed == Owed::Remove {
                    ThreadCommand::Remove { message }
                } else {
                    let content = self.content;
                    ThreadCommand::Edit { message, content }
                }
            }
        };
        let thread = match &self.to {
            To::Thread { thread, .. } => *thread,
            To::NewThread(start) => start.id,
        };
        let refused = match link.tell_thread(thread, command.clone()).await {
            Ok(_) => None,
            Err(error) if is_final(&error) => Some((command, error.to_string())),
            Err(_) => return Outcome::Unsure,
        };
        Outcome::Told { owed, refused }
    }

    async fn look(&self, link: &Link) -> Result<Option<Outcome>, ClientError> {
        let mut since = Since::default();
        let there = self.find(link, &mut since).await?;
        Ok(self.judge(there, &since))
    }

    pub(super) fn judge(&self, there: Option<There>, since: &Since) -> Option<Outcome> {
        match there {
            Some(There { as_written, .. }) => Some(Outcome::Arrived { as_written }),
            None if self.has_started() => Some(Outcome::Arrived { as_written: true }),
            None => self.why_not(since).map(Outcome::NotSent),
        }
    }

    async fn find(&self, link: &Link, since: &mut Since) -> Result<Option<There>, ClientError> {
        if let Some((thread, mut after)) = self.log_to_read() {
            loop {
                let events = link.events(thread, after).await?;
                let Some(last) = events.last() else { break };
                after = last.seq;
                if let Some(there) = self.read(&events, since) {
                    return Ok(Some(there));
                }
            }
        }
        Ok(None)
    }

    fn why_not(&self, since: &Since) -> Option<NotSent> {
        match since {
            Since { archived: true, .. } => Some(NotSent::Archived),
            Since { moved_on: true, .. } => Some(NotSent::MovedOn),
            Since { asked: true, .. } => Some(NotSent::Asked),
            _ => self.is_left_over.then_some(NotSent::LeftOver),
        }
    }

    fn log_to_read(&self) -> Option<(ThreadId, u64)> {
        match &self.to {
            To::Thread { thread, after, .. } => Some((*thread, *after)),
            To::NewThread(start) => self.has_started().then_some((start.id, 0)),
        }
    }

    fn has_started(&self) -> bool {
        self.is_there && matches!(self.to, To::NewThread(_))
    }

    fn is_news(&self, event: &Event) -> bool {
        match self.to {
            To::Thread {
                seen: seen @ 1.., ..
            } => event.seq > seen,
            _ => event.at_ms > self.written_ms,
        }
    }

    pub(super) fn read(&self, events: &[Event], since: &mut Since) -> Option<There> {
        let is_new_thread = matches!(self.to, To::NewThread(_));
        for event in events {
            match &event.kind {
                EventKind::UserMessage {
                    id,
                    device,
                    content,
                    ..
                } => {
                    let is_first_here = is_new_thread && *device == Some(self.own);
                    if *id == self.id || is_first_here {
                        let as_written = says(content) == says(&self.content);
                        return Some(There {
                            message: *id,
                            as_written,
                        });
                    }
                    let is_others = device.is_some_and(|device| device != self.own);
                    since.moved_on |= is_others && self.is_news(event);
                }
                _ if !self.is_news(event) => {}
                EventKind::Archived { .. } => since.archived = true,
                EventKind::Restored => since.archived = false,
                EventKind::Asked { id, .. } => since.asked |= Some(*id) == self.question,
                _ => {}
            }
        }
        None
    }
}
