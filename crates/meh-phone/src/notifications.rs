use crate::sign_ins;
use meh_client::{
    client_state::ClientState,
    notifications::{History, many_finished},
};
use meh_link::api::{
    Index, News,
    notifications::{PushRegistration, RegisterPush, SayWhatRings},
};
use meh_proto::thread::Needs;
use serde_json::{Value, json};

#[derive(Default)]
pub struct Notifications {
    history: Option<History>,
    may_ring: Option<bool>,
    push: Option<Option<PushRegistration>>,
}

impl Notifications {
    pub fn may_ring(&mut self, board: &ClientState, on: bool) {
        if self.may_ring.replace(on) != Some(on) {
            self.say_what_rings(board);
        }
    }

    pub fn registers(&mut self, board: &ClientState, push: Option<PushRegistration>) {
        let push = push.map(|push| PushRegistration {
            knows_spaces: true,
            ..push
        });
        if self.push.as_ref() != Some(&push) {
            self.push = Some(push);
            self.send_push_registration(board);
        }
    }

    pub fn is_back(&self, board: &ClientState) {
        self.say_what_rings(board);
        self.send_push_registration(board);
    }

    fn say_what_rings(&self, board: &ClientState) {
        if let Some(on) = self.may_ring {
            board.says(SayWhatRings {
                needs_you: on,
                finished: on,
            });
        }
    }

    fn send_push_registration(&self, board: &ClientState) {
        if let Some(push) = self.push.clone() {
            board.says(RegisterPush { push });
        }
    }

    pub fn history(&self) -> Option<&History> {
        self.history.as_ref()
    }

    pub fn shows(&mut self, on: bool, security: bool) {
        self.history = on.then(|| History::of(security));
    }

    pub fn forgets(&mut self) {
        self.history = None;
        self.push = None;
    }

    #[cfg(test)]
    pub fn has_push(&self) -> bool {
        self.push.is_some()
    }

    pub fn reaches_back(&mut self) {
        if let Some(history) = &mut self.history {
            history.reach_back();
        }
    }

    pub fn follow(&mut self, board: &ClientState, is_looked_at: bool, now_ms: u64) {
        if let Some(history) = &mut self.history {
            history.follow(board, now_ms);
            if is_looked_at {
                history.is_drawn();
            }
        }
    }

    pub fn reads(&self, board: &mut ClientState, ids: Vec<String>) {
        board.read_notifications(ids, self.history.as_ref());
    }

    pub fn turns(&mut self, board: &mut ClientState, entry: String) {
        let turned = self.history.as_mut().map(|all| all.turns(&entry));
        if turned.unwrap_or_default() {
            self.reads(board, vec![entry]);
        }
    }
}

pub fn alert(index: &Index, news: &News) -> Option<Value> {
    match news {
        News::Alert {
            why, text, threads, ..
        } if threads.len() > 1 => {
            let title = many_finished(threads.len());
            Some(
                json!({"heard": "alert", "threads": threads, "why": why, "text": text, "title": title, "question": null, "choices": []}),
            )
        }
        News::Alert {
            thread, why, text, ..
        } => {
            let title = meh_client::title_and_where(index, *thread);
            let listed = index.threads.get(thread);
            let needs = listed.and_then(|listed| listed.status.needs);
            let permission = meh_client::permissions::waiting_title(index, *thread);
            let asks = listed.filter(|_| needs == Some(Needs::Answer) && permission.is_none());
            let asks = asks.map(|listed| &listed.summary);
            let question = asks.and_then(|asks| asks.question);
            let choices = asks.map_or(&[][..], |asks| &asks.choices);
            Some(
                json!({"heard": "alert", "threads": [thread], "why": why, "text": text, "title": title, "question": question, "choices": choices}),
            )
        }
        News::SignInAlert { to } => {
            let row = meh_client::sign_ins::row(index, *to)?;
            let to = sign_ins::id(*to);
            Some(json!({"heard": "sign_in_alert", "to": to, "title": row.words()}))
        }
        _ => None,
    }
}
