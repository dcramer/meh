use super::{Actor, event_commit::stopped};
use crate::{
    store::{Change, inbox::GoesOn},
    worker::Update,
};
use meh_proto::event::EventKind;

impl Actor {
    pub(super) fn newest_sign_in(&self) -> u64 {
        let sign_ins = self.shared.sign_ins.lock().unwrap();
        let its = sign_ins.get(&self.summary.profile);
        its.copied().unwrap_or_default()
    }

    pub(super) fn has_a_newer_sign_in(&self) -> bool {
        self.newest_sign_in() > self.tried_sign_in
    }

    pub(super) fn tries_the_newer_sign_in(&mut self) -> bool {
        let is_over =
            self.unsaved.is_none() && self.process.is_gone() && !self.is_stopped_by_its_agent();
        let tries = is_over && self.summary.sign_in.is_some() && self.has_a_newer_sign_in();
        if tries {
            self.tries_again = true;
            self.resume(GoesOn::SignedIn);
        }
        tries
    }

    pub(super) fn signed_out(&self) -> EventKind {
        let profile = self.summary.profile;
        let name = self.shared.name.lock().unwrap().clone();
        let text = self
            .shared
            .catalog
            .sign_in_words(self.thread, profile, &name);
        let told = self.shared.signed_out.lock().unwrap().contains(&profile);
        EventKind::SignInNeeded { text, told }
    }

    pub(super) fn start_unheard(&mut self) {
        self.tries_again = false;
        let signed_out = self.signed_out();
        let mut local = self.next_local();
        let (choice, usage) = self.settle_forced_usage(&mut local);
        self.happened(Change {
            events: vec![EventKind::TurnStarted, signed_out, stopped(usage)],
            local: Some(local),
            turn_choice: Some(choice),
            ..Change::default()
        });
    }

    pub(super) fn needs_a_sign_in(&self) {
        if self.has_a_newer_sign_in() {
            return;
        }
        let profile = self.summary.profile;
        self.shared.signed_out.lock().unwrap().insert(profile);
        self.sign_in_works(false);
    }

    pub(super) fn sign_in_works(&self, works: bool) {
        let profile = self.summary.profile;
        let update = Update::SignIn {
            thread: self.thread,
            profile,
            works,
        };
        let _ = self.shared.updates.send(update);
    }
}
