use super::Outpost;
use crate::{log_error, runner::Used, worker::Update};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_proto::{
    content::{Block, Data, Looks},
    event::EventKind,
    id::ThreadId,
};
use std::collections::HashMap;
use tokio::sync::broadcast::error::RecvError;

#[derive(Default)]
struct Turn(Vec<((String, String), Option<Used>)>);

impl Turn {
    fn hears(&mut self, used: Used) -> Option<Used> {
        let key = (used.screen.by.clone(), used.screen.id.clone());
        match self.0.iter_mut().find(|(its, _)| *its == key) {
            Some((_, latest)) => {
                *latest = Some(used);
                None
            }
            None => {
                self.0.push((key, None));
                Some(used)
            }
        }
    }

    fn ends(self) -> impl Iterator<Item = Used> {
        self.0.into_iter().filter_map(|(_, latest)| latest)
    }
}

fn event(
    Used {
        screen, picture, ..
    }: &Used,
) -> Option<EventKind> {
    let mime = meh_screens::mime_of(&picture.0)?;
    Some(EventKind::ScreenUsed {
        by: screen.by.clone(),
        id: screen.id.clone(),
        title: screen.title.clone(),
        about: screen.about.clone(),
        content: vec![Block::Image {
            mime: mime.to_owned(),
            data: Data::Base64(STANDARD.encode(&picture.0)),
            name: Some(screen.title.clone()),
            looks: Looks::default(),
        }],
    })
}

impl Outpost {
    pub async fn follow_what_is_used(self) {
        let mut updates = self.worker().updates();
        let mut turns = HashMap::<ThreadId, Turn>::new();
        loop {
            tokio::select! {
                used = self.0.runtime.screen_used() => {
                    let first = turns.entry(used.thread).or_default().hears(used);
                    self.keep_what_was_used(first).await;
                }
                update = updates.recv() => match update {
                    Ok(Update::Event { thread, event, .. }) if begins_or_ends(&event.kind) => {
                        let turn = turns.remove(&thread).unwrap_or_default();
                        self.keep_what_was_used(turn.ends()).await;
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                }
            }
        }
    }

    async fn keep_what_was_used(&self, all: impl IntoIterator<Item = Used>) {
        for (thread, event) in all
            .into_iter()
            .filter_map(|used| Some((used.thread, event(&used)?)))
        {
            let kept = self.worker().record(thread, event).await;
            log_error("couldn't keep which screen an agent used", kept);
        }
    }
}

fn begins_or_ends(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::TurnStarted | EventKind::TurnFinished { .. } | EventKind::Archived { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{api::OnScreen, pairing::Bytes};

    fn used(id: &str, picture: u8) -> Used {
        Used {
            thread: ThreadId::made_at(1),
            screen: OnScreen {
                by: "toy".into(),
                id: id.into(),
                ..OnScreen::default()
            },
            picture: Bytes(vec![picture]),
        }
    }

    #[test]
    fn a_turn_keeps_the_first_and_the_last_picture_of_each_screen() {
        let mut turn = Turn::default();
        let first = [("a", 1), ("a", 2), ("b", 3), ("a", 4)];
        let first = first.map(|(id, picture)| turn.hears(used(id, picture)));
        let picture = |used: Used| used.picture.0[0];
        assert_eq!(
            first.map(|used| used.map(picture)),
            [Some(1), None, Some(3), None]
        );
        assert_eq!(turn.ends().map(picture).collect::<Vec<_>>(), [4]);
    }
}
