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
    finishes_quietly: bool,
    synced_rings: Option<SayWhatRings>,
    rings_gen: u64,
    push: Option<Option<PushRegistration>>,
}

impl Notifications {
    pub fn with_finishes_quietly(finishes_quietly: bool) -> Self {
        Self {
            finishes_quietly,
            ..Self::default()
        }
    }

    pub fn notify_finished(&self) -> bool {
        !self.finishes_quietly
    }

    pub fn finishes_quietly(&mut self, quietly: bool) {
        if self.finishes_quietly != quietly {
            self.finishes_quietly = quietly;
            self.rings_gen += 1;
        }
    }

    pub fn may_ring(&mut self, on: bool) {
        if self.may_ring.replace(on) != Some(on) {
            self.rings_gen += 1;
        }
    }

    pub fn desired_rings(&self) -> Option<SayWhatRings> {
        self.may_ring.map(|on| SayWhatRings {
            needs_you: on,
            finished: on && !self.finishes_quietly,
        })
    }

    pub fn next_rings_sync(&mut self) -> Option<(u64, SayWhatRings)> {
        let desired = self.desired_rings()?;
        if self.synced_rings.as_ref() == Some(&desired) {
            return None;
        }
        self.rings_gen += 1;
        Some((self.rings_gen, desired))
    }

    pub fn rings_synced(&mut self, generation: u64, sent: SayWhatRings, ok: bool) {
        if generation != self.rings_gen {
            return;
        }
        if ok && self.desired_rings().as_ref() == Some(&sent) {
            self.synced_rings = Some(sent);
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

    pub fn is_back(&mut self, board: &ClientState) {
        self.synced_rings = None;
        self.send_push_registration(board);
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
        self.synced_rings = None;
        self.rings_gen += 1;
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
        News::DeviceAlert { device, about } => {
            let name = index.state.device_name(*device);
            let title = meh_client::device_alerts::line(
                meh_client::device_alerts::About::Concern(*about),
                &[name],
            );
            let text = meh_client::device_alerts::advice(
                meh_client::device_alerts::About::Concern(*about),
            );
            Some(json!({
                "heard": "device_alert",
                "device": device,
                "title": title,
                "text": text,
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_sync_retries_until_acknowledged_and_ignores_stale_generations() {
        let mut notifications = Notifications::with_finishes_quietly(false);
        assert!(notifications.next_rings_sync().is_none());

        notifications.may_ring(true);
        let (first_gen, first_sent) = notifications.next_rings_sync().expect("syncs initial");
        assert!(first_sent.needs_you && first_sent.finished);

        notifications.rings_synced(first_gen, first_sent, false);
        let (retry_gen, retry_sent) = notifications.next_rings_sync().expect("retries after fail");
        assert_eq!(retry_sent, first_sent);

        notifications.finishes_quietly(true);
        notifications.rings_synced(retry_gen, retry_sent, true);
        let (quiet_gen, quiet_sent) = notifications.next_rings_sync().expect("sends quiet pref");
        assert!(quiet_sent.needs_you && !quiet_sent.finished);

        notifications.rings_synced(quiet_gen, quiet_sent, true);
        assert!(notifications.next_rings_sync().is_none());

        notifications.forgets();
        let (_, after_forget) = notifications
            .next_rings_sync()
            .expect("resyncs after reconnect/unpair");
        assert_eq!(after_forget, quiet_sent);
    }

    #[test]
    fn device_alert_emits_a_dedicated_device_alert_event() {
        let mut index = Index::default();
        let device = meh_proto::id::DeviceId::made_at(5);
        index.state.devices.insert(
            device,
            meh_link::shared::Device::new(
                "MacBook".into(),
                meh_link::pairing::DeviceKind::App,
                meh_link::keys::DeviceKey::generate().public(),
            ),
        );
        let news = News::DeviceAlert {
            device,
            about: meh_link::trust_alert::TrustAlert::Joined,
        };
        let said = alert(&index, &news).unwrap();
        assert_eq!(said["heard"], "device_alert");
        assert_eq!(said["device"], json!(device));
        assert_eq!(said["title"], "MacBook joined");
    }
}
