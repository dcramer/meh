use crate::{
    hub::{Hub, HubEvent, Status},
    leaving::Leaving,
    shell::Shell,
    ui::{self, Weight, sentence},
};
use gpui_kit::*;
use meh_client::{
    board::{Board, Problem},
    devices::{Asked, Trials},
    extensions::{self, Newer},
};
use meh_desktop::{
    carried::{self, Carried},
    giving::{self, Giving, REST},
    updater::{Prepared, Then, UpdateError, Updater},
};
use meh_extensions::{Offer, offered};
use meh_link::{
    api::{Index, extensions::KeepExtension},
    client::ClientError,
    release::{LOOK, Version},
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::unbounded_channel;

const DOWNLOAD: &str = "https://meh.tools";
const STARTS_WITHIN: Duration = Duration::from_mins(5);

#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    BuiltFromSource,
    Looking,
    Newest,
    Out(Version),
    ByHand(Version, &'static str),
    Getting(Version),
    Ready(Version),
    Failed(String),
}

pub struct AppUpdates {
    updater: Option<Arc<Updater>>,
    pub standing: Standing,
    pub carried: Vec<Carried>,
    pub giving: Giving,
    pub trials: Trials,
    updated: BTreeMap<String, Instant>,
    tried_by_itself: BTreeSet<(String, String)>,
    asked: BTreeMap<DeviceId, (Asked, Task<()>)>,
    prepared: Option<Prepared>,
    work: Option<Task<()>>,
}

impl AppUpdates {
    pub fn new(updater: Option<Updater>) -> Self {
        let standing = if updater.is_some() {
            Standing::Looking
        } else {
            Standing::BuiltFromSource
        };
        Self {
            updater: updater.map(Arc::new),
            standing,
            carried: vec![],
            giving: Giving::default(),
            trials: Trials::default(),
            updated: BTreeMap::new(),
            tried_by_itself: BTreeSet::new(),
            asked: BTreeMap::new(),
            prepared: None,
            work: None,
        }
    }
}

impl AppUpdates {
    pub fn extension_updated_at(&self, id: &str) -> Option<Instant> {
        let at = *self.updated.get(id)?;
        (at.elapsed() < Trials::SHOWN_FOR).then_some(at)
    }

    pub fn is_asked(&self, id: DeviceId) -> bool {
        self.asked.contains_key(&id)
    }

    pub fn asked(&self) -> BTreeSet<DeviceId> {
        self.asked.keys().copied().collect()
    }

    pub fn tries_again(&mut self) {
        self.tried_by_itself.clear();
    }

    fn follow(&mut self, index: &Index) -> bool {
        self.asked
            .retain(|id, (asked, _)| asked.goes_on(index, *id));
        self.trials.follow(index, Instant::now())
    }
}

impl Hub {
    pub fn newer_extension(&self, offer: &Offer) -> Option<Newer> {
        let kept = self.index.state.extensions.get(&offer.it.id)?;
        extensions::newer(kept, &offer.package, Version::own())
    }

    fn is_whole(&self, offer: &Offer) -> bool {
        let kept = self.index.state.extensions.get(&offer.it.id);
        kept.is_some_and(|kept| kept.is_same(&offer.package))
    }

    pub fn show_only_real_updates(&mut self) {
        let whole = offered().iter().filter(|offer| self.is_whole(offer));
        let whole: BTreeSet<_> = whole.map(|offer| offer.it.id.clone()).collect();
        self.updates.updated.retain(|id, _| whole.contains(id));
    }

    pub fn update_extension(&mut self, offer: &Offer, cx: &mut Context<Self>) {
        self.updates_extension(offer, Board::change, cx);
    }

    fn updates_extension(
        &mut self,
        offer: &Offer,
        change: impl FnOnce(&mut Board, KeepExtension),
        cx: &mut Context<Self>,
    ) {
        let is_seen = !self.is_whole(offer);
        let package = extensions::from_this_app(&offer.package);
        let extension = offer.it.id.clone();
        change(&mut self.board, KeepExtension { extension, package });
        cx.notify();
        if is_seen {
            let at = Instant::now();
            self.updates.updated.insert(offer.it.id.clone(), at);
            self.draw_again_once_shown(cx);
        }
    }

    fn update_extensions(&mut self, cx: &mut Context<Self>) {
        if self.status != Status::Online || self.index.state.no_updates {
            return;
        }
        for offer in offered() {
            if self.newer_extension(offer) != Some(Newer::WantsNothingMore) {
                continue;
            }
            let this = (offer.it.id.clone(), offer.it.mark.clone());
            if self.updates.tried_by_itself.insert(this) {
                self.updates_extension(offer, Board::change_by_itself, cx);
            }
        }
    }

    pub fn follow_updates(&mut self, cx: &mut Context<Self>) {
        self.update_extensions(cx);
        if self.updates.follow(&self.board.index) {
            self.draw_again_once_shown(cx);
        }
    }

    fn draw_again_once_shown(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |hub, cx| {
            cx.background_executor().timer(Trials::SHOWN_FOR).await;
            let _ = hub.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub fn asked_to_start(&mut self, id: DeviceId, cx: &mut Context<Self>) {
        let Some(asked) = Asked::to_start(&self.index, id) else {
            return;
        };
        let gives_up = cx.spawn(async move |hub, cx| {
            cx.background_executor().timer(STARTS_WITHIN).await;
            let _ = hub.update(cx, |hub, cx| hub.didnt_start(id, cx));
        });
        self.updates.asked.insert(id, (asked, gives_up));
        cx.notify();
    }

    pub fn didnt_start(&mut self, id: DeviceId, cx: &mut Context<Self>) {
        self.updates.asked.remove(&id);
        cx.notify();
    }

    pub fn find_carried(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |hub, cx| {
            let carried = cx.background_executor().spawn(async { carried::all() });
            let carried = carried.await;
            let _ = hub.update(cx, |hub, cx| {
                hub.updates.carried = carried;
                hub.prove_carried(cx);
                hub.give_builds(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn update_from_here(&mut self, cx: &mut Context<Self>) {
        self.updates.giving.ask();
        self.give_builds(cx);
        cx.notify();
    }

    pub fn keep_giving(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |hub, cx| {
            while hub.update(cx, |hub, cx| hub.give_builds(cx)).is_ok() {
                cx.background_executor().timer(REST).await;
            }
        })
        .detach();
    }

    pub fn give_builds(&mut self, cx: &mut Context<Self>) {
        let is_ready = self.status == Status::Online && self.leaving.is_none();
        let Some(link) = self.link.clone().filter(|_| is_ready) else {
            return;
        };
        let gateway = link.paired().gateway;
        let AppUpdates {
            giving, carried, ..
        } = &mut self.updates;
        let next = giving.next(&self.board.index, gateway, carried, meh_client::now_ms());
        let Some(give) = next else {
            return;
        };
        let (tells, mut told) = unbounded_channel();
        let given = giving::give(&link, give, None, move |percent| {
            let _ = tells.send(percent);
        });
        cx.spawn(async move |hub, cx| {
            while let Some(percent) = told.recv().await {
                let _ = hub.update(cx, |hub, cx| {
                    if hub.updates.giving.has_taken(percent) {
                        cx.notify();
                    }
                });
            }
            let given = given.await;
            let _ = hub.update(cx, |hub, cx| hub.has_given(gateway, given.err(), cx));
        })
        .detach();
    }

    fn has_given(&mut self, gateway: DeviceId, error: Option<ClientError>, cx: &mut Context<Self>) {
        let was_asked = self.updates.giving.ended(meh_client::now_ms());
        if let Some(error) = error {
            tracing::warn!("exception.message" = %error, "couldn't give the gateway its new mehd");
            if was_asked {
                cx.emit(HubEvent::Problem(Problem {
                    what: format!("Couldn't update {}", self.device_name(gateway)),
                    why: self.why(&error),
                    again: None,
                }));
            }
        }
        self.leave_if_done(cx);
        self.give_builds(cx);
        cx.notify();
    }

    fn prove_carried(&self, cx: &mut Context<Self>) {
        let Some(updater) = self.updates.updater.clone() else {
            return;
        };
        let network = self.runtime();
        cx.spawn(async move |hub, cx| {
            let proof = network.spawn(async move { updater.proof().await }).await;
            let _ = hub.update(cx, |hub, cx| {
                carried::prove(&mut hub.updates.carried, proof.ok().flatten().as_ref());
                hub.give_builds(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn keep_app_updated(&mut self, cx: &mut Context<Self>) {
        if self.updates.updater.is_none() {
            return;
        }
        cx.spawn(async move |hub, cx| {
            loop {
                let looked = hub.update(cx, |hub, cx| {
                    let asked = false;
                    hub.look_for_update(asked, cx);
                });
                if looked.is_err() {
                    return;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    }

    pub fn update_app(&mut self, cx: &mut Context<Self>) {
        self.look_for_update(true, cx);
    }

    pub fn check_for_update(&mut self, cx: &mut Context<Self>) {
        self.look_for_update(false, cx);
    }

    fn look_for_update(&mut self, asked: bool, cx: &mut Context<Self>) {
        let Some(updater) = self.updates.updater.clone() else {
            return;
        };
        let ready = match self.updates.standing {
            Standing::Getting(_) => return,
            Standing::Ready(version) => Some(version),
            _ => None,
        };
        if ready.is_none() {
            self.updates.standing = Standing::Looking;
            cx.notify();
        }
        let network = self.runtime();
        self.updates.work = Some(cx.spawn(async move |hub, cx| {
            let looking = updater.clone();
            let found = network.spawn(async move { looking.newer().await }).await;
            let found = found.unwrap_or(Err(UpdateError::Stopped));
            let _ = hub.update(cx, |hub, cx| hub.prove_carried(cx));
            if let Some(ready) = ready {
                if is_still_right(ready, &found) {
                    return;
                }
                let _ = hub.update(cx, |hub, _| hub.updates.prepared = None);
            }
            let automatic = hub.read_with(cx, |hub, _| !hub.prefs.no_updates);
            let gets_it = asked || automatic.unwrap_or(false);
            let standing = match found {
                Err(error) => Standing::Failed(error.to_string()),
                Ok(None) => Standing::Newest,
                Ok(Some(version)) => match updater.by_hand() {
                    Some(why) => Standing::ByHand(version, why),
                    None if gets_it => Standing::Getting(version),
                    None => Standing::Out(version),
                },
            };
            let getting = match standing {
                Standing::Getting(version) => Some(version),
                _ => None,
            };
            let _ = hub.update(cx, |hub, cx| hub.update_stands(standing, cx));
            let Some(version) = getting else {
                return;
            };
            let prepared = network.spawn(async move { updater.prepare(version).await });
            let prepared = prepared.await.unwrap_or(Err(UpdateError::Stopped));
            let _ = hub.update(cx, |hub, cx| match prepared {
                Ok(prepared) => {
                    hub.updates.prepared = Some(prepared);
                    hub.update_stands(Standing::Ready(version), cx);
                }
                Err(error) => hub.update_stands(Standing::Failed(error.to_string()), cx),
            });
        }));
    }

    fn update_stands(&mut self, standing: Standing, cx: &mut Context<Self>) {
        if let Standing::Failed(why) = &standing {
            tracing::warn!("exception.message" = why, "couldn't update the app");
        }
        self.updates.standing = standing;
        cx.notify();
    }

    pub fn follow_automatic_updates(&mut self, cx: &mut Context<Self>) {
        let off = self.index.state.no_updates;
        let turned_on = self.prefs.no_updates && !off;
        self.remember(cx, |prefs| prefs.no_updates = off);
        if turned_on && matches!(self.updates.standing, Standing::Out(_)) {
            self.look_for_update(false, cx);
        }
    }

    pub fn restart_to_update(&mut self, cx: &mut Context<Self>) {
        let Some(prepared) = self.updates.prepared.take() else {
            return;
        };
        let program = self
            .updates
            .updater
            .as_ref()
            .map(|it| it.program().to_owned());
        let opens_by_itself = prepared.opens_by_itself();
        self.save(cx);
        let swapped = cx.background_spawn(async move { prepared.swap_in(Then::OpenAgain) });
        cx.spawn(async move |hub, cx| {
            let swapped = swapped.await;
            let _ = hub.update(cx, |hub, cx| match swapped {
                Ok(()) if opens_by_itself => cx.quit(),
                Ok(()) => {
                    if let Some(program) = program.filter(|_| cfg!(target_os = "linux")) {
                        cx.set_restart_path(program);
                    }
                    cx.restart();
                }
                Err(error) => {
                    let (what, why) = ("Couldn't update meh", error.to_string());
                    hub.update_stands(Standing::Failed(format!("{what}: {why}")), cx);
                    cx.emit(HubEvent::Problem(Problem {
                        what: what.into(),
                        why,
                        again: None,
                    }));
                }
            });
        })
        .detach();
    }

    pub fn update_while_quitting(&mut self) {
        let Some(prepared) = self.updates.prepared.take() else {
            return;
        };
        let swapping = std::thread::spawn(move || prepared.swap_in(Then::Quit));
        if let Ok(Err(error)) = swapping.join() {
            tracing::warn!("exception.message" = %error, "couldn't update the app");
        }
    }
}

fn is_still_right(ready: Version, found: &Result<Option<Version>, UpdateError>) -> bool {
    let offered = found.as_ref().ok();
    offered.is_none_or(|offered| *offered == Some(ready))
}

impl Standing {
    fn words(&self) -> String {
        match self {
            Self::BuiltFromSource => "You built this one, so updating it is on you.".into(),
            Self::Looking => "Checking for updates.".into(),
            Self::Newest => "This is the newest version.".into(),
            Self::Out(version) => format!("{} is out.", version.title()),
            Self::ByHand(version, why) => format!("{} is out. {why}.", version.title()),
            Self::Getting(version) => format!("Downloading {}.", version.name()),
            Self::Ready(version) => format!("{} is ready.", version.title()),
            Self::Failed(why) => sentence(&format!("couldn't update: {why}")),
        }
    }
}

impl Shell {
    pub fn app_update(&self, cx: &mut Context<Self>) -> (Option<String>, Option<Stateful<Div>>) {
        self.app_update_with("Restart to update", Weight::Plain, cx)
    }

    fn app_update_with(
        &self,
        restart: &'static str,
        weight: Weight,
        cx: &mut Context<Self>,
    ) -> (Option<String>, Option<Stateful<Div>>) {
        let standing = self.hub.read(cx).updates.standing.clone();
        let is_news = !matches!(
            standing,
            Standing::BuiltFromSource | Standing::Looking | Standing::Newest
        );
        let words = is_news.then(|| standing.words());
        let button = match standing {
            Standing::Ready(_) => Some(restart),
            Standing::Out(_) => Some("Update"),
            Standing::ByHand(..) => Some("Download it"),
            Standing::Failed(_) => Some("Try again"),
            _ => None,
        };
        let button = button.map(|name| {
            ui::button("app-update", name, weight, cx).on_click(cx.listener(
                move |shell, _, _, cx| match standing {
                    Standing::ByHand(..) => cx.open_url(DOWNLOAD),
                    Standing::Ready(_) => shell.hub.update(cx, |hub, cx| {
                        hub.leave(Leaving::RestartToUpdate, cx);
                    }),
                    _ => shell.hub.update(cx, Hub::update_app),
                },
            ))
        });
        (words, button)
    }

    pub fn render_app_update(&self, cx: &mut Context<Self>) -> AnyElement {
        let (_, button) = self.app_update_with("Update meh", Weight::Main, cx);
        let words = self.hub.read(cx).updates.standing.words();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .w_full()
            .child(div().min_w_0().child(words))
            .children(button)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{UpdateError, Version, is_still_right};

    #[test]
    fn a_version_thats_withdrawn_isnt_started() {
        let ready = Version::new(0, 4, 2);
        assert!(is_still_right(ready, &Ok(Some(ready))));
        assert!(is_still_right(ready, &Err(UpdateError::Stopped)));
        assert!(!is_still_right(ready, &Ok(None)));
        assert!(!is_still_right(ready, &Ok(Some(Version::new(0, 4, 3)))));
    }
}
