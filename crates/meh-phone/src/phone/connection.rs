use super::{Actor, Done, ISNT_PAIRED, LEFT, Standing};
use crate::{
    draft_migration,
    lock::{self, Lock},
    models::Models,
    new_thread::Starting,
    notifications, paired,
    panel::Panel,
    session_state::{self, Last},
    settings::{self, Prefs},
    sign_ins::SignIns,
};
use meh_client::{
    access_revoked::{AccessRevoked, AccessRevokedStore},
    client_state::Stores,
    link::{Link, Told, forget_this_app},
    now_ms,
    search::Looking,
    skills::Offers,
};
use meh_client_mock::{Mock, Pacing, Scenario};
use meh_link::{api::News, client::Paired, keys::DeviceKey, reporting};
use serde_json::{Value, json};
use std::time::Duration;

impl Actor {
    pub(super) fn resume(&mut self) {
        match (paired::with(&self.home), self.shut_out.get()) {
            (Some(_), Some(AccessRevoked::Removed)) => {
                self.standing = Standing::Removed("This device was removed.".into());
            }
            (Some(paired), Some(AccessRevoked::Blocked)) => {
                self.standing = Standing::Suspended;
                self.connect(paired);
            }
            (Some(paired), None) => {
                self.connect(paired);
            }
            (None, _) => {
                self.shut_out.set(None);
            }
        }
    }

    pub(super) fn forget_gateway(&mut self) {
        self.leaves_its_gateway();
        self.forgets_older_drafts();
        self.board.forgets();
        self.project_icons.clear();
        let _ = std::fs::remove_file(self.home.join("folded.json"));
        self.you.forgets();
        self.page
            .set_conversation_view(self.you.last().conversation_view());
        if self.mock.is_none()
            && let Err(error) = reporting::forget(&self.home)
        {
            meh_telemetry::report!(error, "couldn't forget the diagnostics setting");
        }
        self.tell(json!({"heard": "left_gateway"}));
    }

    pub(super) fn forgets(&mut self, id: Option<u64>) {
        if self.mock.is_some() {
            return self.exit_mock(id);
        }
        let Some(link) = &self.board.link else {
            return self.reply(id, Err(ISNT_PAIRED.into()));
        };
        let (paired, done) = (link.paired().clone(), self.done.clone());
        let key = DeviceKey::load_or_create(&paired::key_file(&self.home));
        self.runtime.spawn(async move {
            if let Ok(key) = key {
                let gone =
                    tokio::time::timeout(Duration::from_secs(5), forget_this_app(paired, key));
                let _ = gone.await;
            }
            let _ = done.send(Done::Forgot(id));
        });
    }

    pub(super) fn forgot(&mut self, id: Option<u64>) {
        self.pairing_attempt += 1;
        self.shut_out.set(None);
        self.forget_gateway();
        self.lock.forget();
        self.tell_drafts();
        paired::forgets(&self.home);
        self.set_standing(Standing::Unpaired);
        self.reply(id, Ok(Value::Null));
    }

    pub(super) fn save(&self, paired: &Paired) {
        if self.mock.is_none() {
            paired::keeps(&self.home, paired);
        }
    }

    pub(super) fn follow_diagnostics(&self) {
        if self.mock.is_some() {
            return;
        }
        let state = &self.board.index.state;
        state.apply_to_reports();
        if let Err(error) = reporting::save(&self.home, state) {
            meh_telemetry::report!(error, "couldn't save the diagnostics setting");
        }
    }

    fn leaves_its_gateway(&mut self) {
        self.news = None;
        self.last_heard_ms = None;
        self.told_outbox = 0;
        self.has_synced = false;
        self.page.close();
        self.starting = Starting::default();
        let closed = self.space_form.reset();
        self.tell_each(closed);
        let closed = self.permission_sheet.reset();
        self.tell_each(closed);
        self.models = Models::default();
        self.looking = Looking::default();
        self.copies.forget();
        self.handed.forgets();
        self.you.leaves_its_gateway();
        self.sign_ins = SignIns::default();
        let closed = self.service.is_shut_out();
        self.tell_each(closed);
        self.offers = Offers::default();
        self.notifications.forgets();
        (self.panel, self.large) = (Panel::default(), None);
        self.draft_generations
            .values_mut()
            .for_each(|generation| *generation += 1);
        self.told_new = None;
        self.gateway_generation += 1;
        self.operation_generation += 1;
        self.clear_toasts();
        self.savings.forgets();
        self.tell(self.savings.said());
        let locked = std::mem::take(&mut self.lock.waits).into_iter();
        let ids = locked.map(|it| it.id).chain(self.outside.leaves());
        for id in ids.filter(Option::is_some) {
            self.reply(id, Err(LEFT.into()));
        }
    }

    pub(super) fn enter_mock(&mut self, id: Option<u64>, scenario: &str, instant: bool) {
        let Ok(scenario) = scenario.parse::<Scenario>() else {
            return self.reply(id, Err(format!("Unknown mock scenario: {scenario}")));
        };
        let pacing = if instant {
            Pacing::Instant
        } else {
            Pacing::Interactive
        };
        let mock = Mock::for_device(scenario, pacing, meh_link::pairing::DeviceKind::Phone);
        self.leaves_its_gateway();
        self.shut_out = AccessRevokedStore::memory();
        self.lock.turns_into(Lock::memory());
        self.prefs = Prefs::memory();
        self.notifications.finishes_quietly(false);
        self.you.remembers(Last::default());
        self.page
            .set_conversation_view(self.you.last().conversation_view());
        self.board.swap_stores(Stores::memory());
        self.copies.moves_to(self.board.local());
        let link = mock.link(self.runtime.clone());
        self.news = Some(link.follow());
        self.board.connects(link);
        self.mock = Some(mock);
        self.set_standing(Standing::Connecting);
        self.tell_drafts();
        self.reply(id, Ok(Value::Null));
    }

    pub(super) fn exit_mock(&mut self, id: Option<u64>) {
        self.mock = None;
        self.leaves_its_gateway();
        let stores = match paired::stores_in(&self.home) {
            Ok(stores) => stores,
            Err(error) => return self.reply(id, Err(error.to_string())),
        };
        self.board.swap_stores(stores);
        self.copies.moves_to(self.board.local());
        self.shut_out = AccessRevokedStore::open(&self.home);
        self.lock.turns_into(Lock::load(lock::file(&self.home)));
        self.prefs = Prefs::load(settings::prefs_file(&self.home));
        self.notifications
            .finishes_quietly(self.prefs.finishes_quietly());
        self.you
            .remembers(Last::load(session_state::file(&self.home)));
        self.page
            .set_conversation_view(self.you.last().conversation_view());
        self.tell_drafts();
        self.set_standing(Standing::Unpaired);
        self.resume();
        self.reply(id, Ok(Value::Null));
    }

    pub(super) fn connect(&mut self, paired: Paired) {
        self.news = None;
        self.page.close();
        self.has_synced = false;
        let key = match DeviceKey::load_or_create(&paired::key_file(&self.home)) {
            Ok(key) => key,
            Err(error) => return self.set_standing(Standing::Offline(error.to_string())),
        };
        match Link::new(paired, key, self.runtime.clone()) {
            Ok(link) => {
                self.news = Some(link.follow());
                self.sync.set_list_outdated(true);
                self.board.connects(link);
                if !self.shut_out.is_shut_out() {
                    self.board.recalls();
                    self.bring_project_icons();
                    self.dirty = true;
                    self.set_standing(Standing::Connecting);
                }
            }
            Err(error) => {
                if !self.shut_out.is_shut_out() {
                    self.set_standing(Standing::Offline(paired::words(&error)));
                }
            }
        }
    }

    pub(super) fn pair(&mut self, id: Option<u64>, link: &str, code: &str, name: String) {
        let (addresses, code) = match paired::invited(link, code) {
            Ok(invited) => invited,
            Err(why) => return self.reply(id, Err(why.into())),
        };
        self.pairing_attempt += 1;
        let attempt = self.pairing_attempt;
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let paired = paired::pairs(addresses, code, name).await;
            let _ = done.send(Done::Paired(attempt, paired, id));
        });
    }

    pub(super) fn paired(
        &mut self,
        attempt: u64,
        result: Result<Box<(Paired, DeviceKey)>, String>,
        id: Option<u64>,
    ) {
        match result {
            Ok(paired) => {
                let (paired, key) = *paired;
                if attempt != self.pairing_attempt {
                    self.runtime.spawn(async move {
                        let _ = forget_this_app(paired, key).await;
                    });
                    return self.reply(id, Err("Pairing was cancelled".into()));
                }
                let same_gateway =
                    paired::kept_in(&self.home).is_some_and(|was| was.is_same_gateway(&paired));
                if let Err(error) = key.replace(&paired::key_file(&self.home)) {
                    return self.reply(id, Err(format!("Couldn't keep this phone's key: {error}")));
                }
                if !same_gateway {
                    self.forget_gateway();
                }
                self.save(&paired);
                self.shut_out.set(None);
                self.told_new = None;
                self.starting = Starting::default();
                self.models = Models::default();
                if same_gateway
                    && draft_migration::file(&self.home).exists()
                    && let Ok(stores) = paired::stores_in(&self.home)
                {
                    self.board.swap_stores(stores);
                    self.copies.moves_to(self.board.local());
                }
                self.connect(paired);
                self.tell_drafts();
                self.tell_standing();
                self.hand_over_saved();
                self.reply(id, Ok(Value::Null));
            }
            Err(error) => {
                if attempt == self.pairing_attempt {
                    self.reply(id, Err(error));
                } else {
                    self.reply(id, Err("Pairing was cancelled".into()));
                }
            }
        }
    }

    pub(super) fn told(&mut self, told: Told) {
        if !matches!(told, Told::Reached | Told::News(_)) {
            self.board.is_cut_off();
            self.sync.set_list_outdated(true);
            self.dirty = true;
            self.sign_ins.is_cut_off();
        }
        match told {
            Told::Reached => {
                self.last_heard_ms = Some(now_ms());
                let was_shut_out = self.shut_out.is_shut_out();
                if was_shut_out {
                    self.shut_out.set(None);
                    self.pairing_attempt += 1;
                    if !self.board.knows_a_list() {
                        self.board.recalls();
                        self.bring_project_icons();
                    }
                    self.tell_drafts();
                    self.hand_over_saved();
                }
                self.board.reaches();
                if let Standing::Connecting | Standing::Offline(_) | Standing::Suspended =
                    self.standing
                {
                    let next = match self.board.knows_a_list() {
                        true => Standing::Online,
                        false => Standing::Connecting,
                    };
                    if self.standing == next && was_shut_out {
                        self.tell_standing();
                    } else {
                        self.set_standing(next);
                    }
                } else if was_shut_out {
                    self.tell_standing();
                }
                self.dirty = true;
            }
            Told::News(news) => {
                self.last_heard_ms = Some(now_ms());
                match &news {
                    News::All { .. } => {
                        let was_shut_out = self.shut_out.is_shut_out();
                        if was_shut_out {
                            self.shut_out.set(None);
                            self.pairing_attempt += 1;
                            self.tell_drafts();
                            self.hand_over_saved();
                        }
                        self.has_synced = true;
                        self.sync.set_list_outdated(false);
                        self.you.has_a_fresh_list();
                        if self.standing == Standing::Online && was_shut_out {
                            self.tell_standing();
                        } else {
                            self.set_standing(Standing::Online);
                        }
                    }
                    News::Alert { .. } | News::SignInAlert { .. } | News::DeviceAlert { .. } => {
                        if self.dirty || self.board.has_changed() {
                            self.flush();
                        }
                        self.tell_each(notifications::alert(&self.board.index, &news));
                    }
                    _ => {}
                }
                let learns = matches!(news, News::All { .. } | News::State { .. });
                let spaces_changed = matches!(news, News::Space { .. });
                let is_back = matches!(news, News::All { .. });
                self.board.hears(news);
                self.refresh_offline_artifact_if_online();
                let sign_in = self.sign_ins.follow(&self.board.index);
                self.tell_each(sign_in);
                let provider_sign_in = self.sign_ins.follow_provider(&self.board.index);
                self.tell_each(provider_sign_in);
                self.keep_up_with_skills();
                if learns || spaces_changed {
                    self.follow_diagnostics();
                }
                if is_back {
                    self.notifications.is_back(&self.board);
                    self.sync_rings();
                    self.copies.is_back();
                    self.project_icons.reset_in_flight();
                    self.panel.tries_pictures_again();
                    if let Some(large) = &mut self.large {
                        large.reconnected();
                    }
                    self.send_answered_early();
                    let finishes = self.sign_ins.finishes_provider_again();
                    self.finish_provider_sign_in(finishes);
                    if let Some(to) = self.sign_ins.waited() {
                        self.sign_in(to);
                    }
                }
                if learns || spaces_changed {
                    self.bring_project_icons();
                }
                if let Some(link) = &self.board.link {
                    self.copies.keep_up(link, &self.board.index);
                }
                if learns
                    && let Some(link) = &self.board.link
                    && let Some(addresses) = link.learn(&self.board.index.state)
                {
                    let mut paired = link.paired().clone();
                    paired.addresses = addresses;
                    self.save(&paired);
                }
                self.dirty = true;
            }
            Told::Offline(why) => self.set_standing(Standing::Offline(why)),
            Told::Refused(why) => {
                let was_removed = self.shut_out.is_removed();
                self.shut_out.set(Some(AccessRevoked::Removed));
                self.operation_generation += 1;
                let closed = self.space_form.reset();
                self.tell_each(closed);
                let closed = self.permission_sheet.reset();
                self.tell_each(closed);
                let closed = self.service.is_shut_out();
                self.tell_each(closed);
                self.clear_toasts();
                self.board.was_refused();
                let next = Standing::Removed(why);
                if self.standing == next && !was_removed {
                    self.tell_standing();
                } else {
                    self.set_standing(next);
                }
            }
            Told::Suspended => {
                let was_blocked = self.shut_out.is_blocked();
                self.shut_out.set(Some(AccessRevoked::Blocked));
                self.operation_generation += 1;
                let closed = self.space_form.reset();
                self.tell_each(closed);
                let closed = self.permission_sheet.reset();
                self.tell_each(closed);
                let closed = self.service.is_shut_out();
                self.tell_each(closed);
                self.clear_toasts();
                if self.standing == Standing::Suspended && !was_blocked {
                    self.tell_standing();
                } else {
                    self.set_standing(Standing::Suspended);
                }
            }
            Told::TooOld => self.set_standing(Standing::TooOld),
            Told::Moved(paired) => {
                self.save(&paired);
                self.connect(*paired);
            }
        }
    }
}
