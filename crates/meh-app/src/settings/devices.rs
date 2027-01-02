mod agent_limit;
mod channel;
mod client;
mod disk;
mod list;
mod load;
mod load_chart;
mod threads;

use crate::{
    app_state::AppState,
    groups::Grouped,
    logos,
    overlays::{
        Line, Overlay,
        stop_threads::{
            BlockerQuery, StopThreads, ThreadStops, check_failed_message, is_lost_connection,
            started_notice,
        },
        then,
    },
    settings::habitat::HabitatOf,
    shell::{At, Shell},
    theme::{button_ground, look},
    ui::{
        self, Unavailable as _, Weight,
        rows::{Head, Row, failed, group, panel, section},
        sentence,
    },
    update_ring,
    updates::Standing,
};
use gpui_kit::*;
use meh_client::{actions::LooksForUpdates, link::Link};
use meh_client::{
    device_alerts::{self, About, Answer, Ask},
    devices::{self, Act, Shows, Sign},
    formatting::{self, capital},
    reachability::{ISNT_ON_A_NETWORK, Reachability},
    sidebar::Page,
    update_summary,
};
use meh_desktop::gateway_migration;
use meh_link::{
    api::{
        Scope, WorkerInfo,
        devices::{DeviceIs, DeviceState},
        gateway_migration::{BlockingThread, CancelMove, MoveBlockers},
        members::{Leave, RemoveDevice, ResumeDevice, SettleQuestion, SuspendDevice},
        settings::{Change, Named},
        updates::{UpdateState, UpdateTarget},
    },
    pairing::DeviceKind,
    placement,
    release::{self, BuildNumber, Channel},
    shared::{Device, Gateway},
    trust_alert::{Suspended, TrustAlert},
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, rc::Rc, time::Instant};

pub use threads::Manages;

const DAY: u64 = 24 * 60 * 60;

const CANT_UPDATE: &str = "Can't update";

pub fn is_slow(name: &str) -> String {
    format!("This is slower than usual. {name} is still starting.")
}

fn resumes(device: DeviceId) -> ResumeDevice {
    let since_ms = None;
    ResumeDevice { device, since_ms }
}

impl AppState {
    pub(crate) fn gateway(&self) -> Option<DeviceId> {
        self.link.as_ref().map(|link| link.paired().gateway)
    }

    pub(crate) fn a_device_needs_you(&self, is_adding_a_device: bool) -> bool {
        let index = &self.index;
        let may_answer = index.may_answer.contains(&self.device);
        let is_for_others =
            |id: &DeviceId| !may_answer && index.questions.iter().any(|its| its.device == *id);
        let mut devices = index.state.devices.keys();
        devices.any(|id| index.device(*id).needs_you && !is_for_others(id))
            || !may_answer && !is_adding_a_device && !self.asks().is_empty()
    }
}

impl Shell {
    pub fn render_devices(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let can_admin = self.hub.read(cx).may(Scope::Admin);
        let listed = self.hub.read(cx).listed_devices();
        let clients_count = self.listed_clients(cx).len();
        let search = self.search_page(Page::Devices, listed.len() + clients_count, window, cx);
        let mut head = Head::new("Devices");
        if can_admin {
            if let Some(all) = self.update_all(cx) {
                head = head.action(all);
            }
            let add = ui::button("new-device", "Add device", Weight::Main, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.add_computer(window, cx)));
            head = head.action(add);
        }
        let mut content = vec![head.render()];
        let list = self.device_list(listed, &search, self.room_on_a_page(window), cx);
        let clients = self.render_clients(&search, cx);
        let is_searching = search.is_on();
        content.extend(self.render_asks_here(cx));
        content.extend(search.field);
        if list.is_none() && clients.is_none() && is_searching {
            content.push(ui::nothing_found(cx));
        } else {
            content.extend(list);
            content.extend(clients);
        }
        if can_admin {
            content.push(self.render_updates(cx));
        }
        content
    }

    pub fn asks(&self, cx: &App) -> Vec<Ask> {
        match self.is_adding_a_device() {
            true => vec![],
            false => self.hub.read(cx).asks(),
        }
    }

    fn asks_here(&self, cx: &App) -> Vec<Ask> {
        let idle = match self.is_adding_a_device() {
            true => vec![],
            false => device_alerts::run_nothing(&self.hub.read(cx).index),
        };
        self.asks(cx).into_iter().chain(idle).collect()
    }

    fn render_asks_here(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.asks_here(cx).into_iter();
        let rows: Vec<_> = all.map(|open| self.ask_row(open, cx)).collect();
        (!rows.is_empty()).then(|| section("Needs you", rows))
    }

    fn ask_row(&self, ask: Ask, cx: &mut Context<Self>) -> Stateful<Div> {
        let hub = self.hub.read(cx);
        let (id, about) = (ask.device, ask.about);
        let update = self.update_of(id, cx);
        let is_outdated = about == About::Concern(TrustAlert::Outdated);
        let waits = self.what_it_waits_for(&update, cx);
        let detail = if is_outdated && update.can.is_none() && !waits.is_empty() {
            waits
        } else {
            device_alerts::detail(&hub.index, &ask, meh_client::now_ms())
        };
        let row = Row::new(hub.ask_line(about, id))
            .icon(logos::device(hub, id), cx)
            .detail(detail);
        let answers = self.answers_to(&ask, cx);
        row.control(div().flex().gap(px(8.)).children(answers))
            .render(cx)
    }

    pub(crate) fn answers_to(&self, ask: &Ask, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let hub = self.hub.read(cx);
        let (id, about) = (ask.device, ask.about);
        let is_own = id == hub.device;
        let can_admin = hub.may(Scope::Admin);
        let can_trust_act = hub.is_trusted_admin();
        let can_manage = hub.may(Scope::Manage);
        let update = self.update_of(id, cx);
        ask.answers
            .iter()
            .copied()
            .filter_map(|answer| {
                let allowed = match answer {
                    Answer::Remove if is_own => true,
                    Answer::SignIn(_) => can_manage,
                    Answer::Remove | Answer::Suspend | Answer::Settle(_) => can_trust_act,
                    Answer::Update | Answer::RunNoThreads => can_admin,
                };
                if !allowed {
                    return None;
                }
                if answer == Answer::Update {
                    let act = update.can?;
                    return Some(self.update_button(id, act, cx));
                }
                let key = format!("{answer:?}-{about:?}-{id}");
                let label = device_alerts::label(answer, about);
                let button = ui::button(SharedString::from(key), label, Weight::Plain, cx);
                Some(
                    button.on_click(cx.listener(move |shell, _, window, cx| match answer {
                        Answer::Update => {}
                        Answer::Remove => shell.ask_to_remove(id, window, cx),
                        Answer::Suspend => shell.change(SuspendDevice { device: id }, cx),
                        Answer::Settle(concern) => shell.change(
                            SettleQuestion {
                                device: id,
                                question: concern,
                                since_ms: None,
                            },
                            cx,
                        ),
                        Answer::RunNoThreads => shell.change(
                            Change::DeviceThreads {
                                device: id,
                                on: false,
                            },
                            cx,
                        ),
                        Answer::SignIn(profile) => shell.sign_in_on(id, profile, window, cx),
                    })),
                )
            })
            .collect()
    }

    fn suspended_row(
        &self,
        id: DeviceId,
        suspended: Suspended,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let can_trust_act = self.hub.read(cx).is_trusted_admin();
        let since = formatting::when(suspended.since_ms, meh_client::now_ms());
        let row =
            Row::new(format!("Blocked {since}")).detail(device_alerts::why_suspended(&suspended));
        if !can_trust_act {
            return row.render(cx);
        }
        let resume = ui::button("resume", "Unblock", Weight::Plain, cx)
            .on_click(cx.listener(move |shell, _, _, cx| shell.change(resumes(id), cx)));
        let is_copied = suspended.why == Some(TrustAlert::CopiedKey);
        let remove = is_copied.then(|| {
            ui::button("suspended-remove", "Remove…", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.ask_to_remove(id, window, cx)),
            )
        });
        let controls = div().flex().gap(px(8.)).child(resume).children(remove);
        row.control(controls).render(cx)
    }

    fn update_all(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let workers: Vec<_> = self.hub.read(cx).index.workers.keys().copied().collect();
        let is_ready = |id: &DeviceId| {
            let sign = self.sign(*id, &self.update_of(*id, cx), cx);
            sign.is_some_and(|sign| sign.shows == Shows::Ready && sign.act.is_some())
        };
        let ready: Vec<_> = workers.into_iter().filter(is_ready).collect();
        (ready.len() > 1).then(|| {
            ui::button("update-all", "Update all", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, _, cx| shell.update_devices(ready.clone(), cx)),
            )
        })
    }

    pub(super) fn is_a_client(&self, id: DeviceId, cx: &App) -> bool {
        let hub = self.hub.read(cx);
        self.gateway(cx) != Some(id) && devices::is_client(&hub.index, id)
    }

    pub(crate) fn gateway(&self, cx: &App) -> Option<DeviceId> {
        self.hub.read(cx).gateway()
    }

    fn update_of(&self, id: DeviceId, cx: &App) -> UpdateState {
        self.hub.read(cx).index.update_of(id).unwrap_or_default()
    }

    fn what_it_waits_for(&self, update: &UpdateState, cx: &App) -> String {
        devices::what_it_waits_for(&self.hub.read(cx).index, update, meh_client::now_ms())
    }

    fn sign(&self, id: DeviceId, update: &UpdateState, cx: &App) -> Option<Sign> {
        let hub = self.hub.read(cx);
        if hub.index.has_updated(&UpdateTarget::Device { device: id }) {
            return Some(Sign::updated());
        }
        let waits = self.what_it_waits_for(update, cx);
        let is_asked = hub.updates.is_asked(id);
        devices::sign(update, &waits, is_asked, &hub.device_name(id))
    }

    fn has_failed_to_update(&self, id: DeviceId, update: &UpdateState, cx: &App) -> bool {
        let is_trying_again = |sign: Sign| sign.act.is_none();
        update.has_failed() && !self.sign(id, update, cx).is_some_and(is_trying_again)
    }

    fn sign_icon(&self, id: DeviceId, sign: Sign, cx: &Context<Self>) -> Stateful<Div> {
        let proven = self.hub.read(cx).updates.trials.share(id, Instant::now());
        let ring = update_ring::draw(sign.shows, proven, format!("ring-{id}"), cx);
        if sign.act.is_some() {
            let key = SharedString::from(format!("start-{id}"));
            return ui::icon_button_with(ring, key, sign.words, &self.holes, cx)
                .on_click(self.starts_update(id, cx));
        }
        let key = SharedString::from(format!("updating-{id}"));
        update_ring::still(ring, key, sign.words, &self.holes)
    }

    fn starts_update(
        &self,
        id: DeviceId,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |shell, _, _, cx| {
            cx.stop_propagation();
            shell.update_devices(vec![id], cx);
        })
    }

    fn where_the_gateway_moves(&self, id: DeviceId, cx: &App) -> Option<String> {
        let hub = self.hub.read(cx);
        let slow = hub.index.slow_move.as_ref();
        let to = hub.moves_to.or(slow.map(|slow| slow.to))?;
        if to == id {
            return Some("Taking over as your gateway".to_owned());
        }
        if self.gateway(cx) != Some(id) {
            return None;
        }
        let slow = slow.filter(|slow| slow.to == to);
        let name = slow.map_or_else(|| hub.device_name(to), |slow| slow.name.clone());
        Some(format!("Moving the gateway to {name}"))
    }

    fn moves_the_gateway(&self, id: DeviceId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = self.where_the_gateway_moves(id, cx)?;
        let slow = self.hub.read(cx).index.slow_move.as_ref();
        let slow = slow.map(|slow| is_slow(&slow.name));
        Some(match slow {
            Some(slow) => self.moves_slowly(words, slow, cx),
            None => ui::busy(words, cx),
        })
    }

    fn moves_slowly(&self, words: String, slow: String, cx: &mut Context<Self>) -> AnyElement {
        let says = div()
            .flex_1()
            .min_w_0()
            .child(ui::busy(words, cx))
            .child(ui::quiet(slow, cx).pl(px(23.)));
        div()
            .flex()
            .items_start()
            .gap(px(12.))
            .child(says)
            .child(self.cancels_the_move(cx))
            .into_any_element()
    }

    pub fn cancels_the_move(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let does = cx.listener(|shell, _, window, cx| shell.cancel_move(window, cx));
        ui::button("cancel-move", "Cancel", Weight::Plain, cx).on_click(does)
    }

    #[expect(clippy::disallowed_methods, reason = "the page shows that it goes")]
    fn cancel_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        self.hub.update(cx, |hub, _| hub.cancels_move = true);
        let still = self.hub.read(cx).gateway_name();
        self.ask_either(
            link.tell(CancelMove {}),
            window,
            cx,
            move |shell, did, _, cx| match did {
                Ok(()) => {
                    let words = format!("Move canceled. {still} is still your gateway.");
                    shell.done_unseen(words, cx);
                }
                Err(error) => {
                    shell.hub.update(cx, |hub, _| hub.cancels_move = false);
                    shell.failed("Couldn't cancel the move", &error, cx);
                }
            },
        );
    }

    fn suspended(&self, id: DeviceId, cx: &App) -> Option<Suspended> {
        let devices = &self.hub.read(cx).index.state.devices;
        devices.get(&id)?.suspended
    }

    fn app_row(&self, at: usize, id: DeviceId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let hub = self.hub.read(cx);
        let device = hub.index.state.devices.get(&id)?;
        let (name, is_own) = (device.name.clone(), id == hub.device);
        let its = hub.index.device(id);
        let is_suspended = its.is == DeviceIs::Suspended;
        let what = match device.kind {
            _ if is_suspended => "Blocked",
            DeviceKind::Script => "Script",
            _ => "",
        };
        let icon = logos::device(hub, id);
        let is_known = hub.index.apps.contains_key(&id) && !is_suspended;
        let seen = is_known.then(|| devices::seen(&its, meh_client::now_ms()));
        let has_menu = is_own || hub.may(Scope::Admin);
        let more = has_menu.then(|| {
            ui::more(("app", at), &self.spots, &self.holes, cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    let at = shell.spots.menu(("app", at));
                    shell.show_device_menu(id, at, window, cx)
                },
            ))
        });
        let row = Row::new(name).icon(icon, cx);
        let row = if is_own {
            row.detail("This app")
        } else {
            row.detail(joined(&[what.to_owned(), seen.unwrap_or_default()]))
        };
        let row = match more {
            Some(more) => row.control(more),
            None => row,
        }
        .on_one_line()
        .opens(
            SharedString::from(format!("client-{id}")),
            cx.listener(move |shell, _, window, cx| shell.go(At::Device(id), window, cx)),
        );
        Some(row.render(cx))
    }

    fn render_updates(&self, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let on = !hub.index.state.no_updates;
        let is_own_build = hub.updates.standing == Standing::BuiltFromSource;
        let on_own_builds = hub.index.state.followed_channel() == Channel::Dev;
        let is_looking = self.is_doing(|_: &LooksForUpdates| true, cx);
        let said = match &self.fields.check {
            _ if is_looking => "Looking".to_owned(),
            None => "meh also checks by itself.".to_owned(),
            Some(words) => words.clone(),
        };
        let look = ui::button("check", "Check now", Weight::Plain, cx)
            .unavailable(is_looking, Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.look_for_updates(window, cx)));
        let switch = ui::switch("updates", "Update automatically", on, cx).on_click(cx.listener(
            move |shell, _, _, cx| shell.change(Change::AutomaticUpdates { on: !on }, cx),
        ));
        let behind = format!(
            "Devices more than {} days out of date can't start threads until they're updated.",
            release::MAY_BE_BEHIND.as_secs() / DAY
        );
        let (words, button) = self.app_update(cx);
        let own = words.map(|words| Row::new("This app").detail(words).show_some(button));
        let rows = [
            Row::new("Check for updates").detail(said).control(look),
            Row::new("Update automatically")
                .detail(match on {
                    true if on_own_builds => {
                        "Your agents and skills. meh itself updates when you install a build."
                    }
                    true if is_own_build => {
                        "Your agents, extensions and skills, and each device. You built this app yourself, so meh can't update it."
                    }
                    true => "This app, your agents, extensions and skills, and each device.",
                    false => behind.as_str(),
                })
                .control(switch),
        ];
        section(
            "Updates",
            self.channel_row(cx)
                .into_iter()
                .chain(own)
                .chain(rows)
                .map(|row| row.render(cx)),
        )
    }

    fn look_for_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_doing(|_: &LooksForUpdates| true, cx) {
            return;
        }
        self.hub.update(cx, |hub, cx| hub.check_for_update(cx));
        self.does_then(LooksForUpdates, window, cx, |shell, found, _, cx| {
            let at = formatting::clock(meh_client::now_ms());
            shell.fields.check = found.map(|found| match found {
                Ok(found) => {
                    let said = update_summary::said(&shell.hub.read(cx).index, &found);
                    format!("{said}. Checked at {at}.")
                }
                Err(why) => sentence(&why.words()),
            });
            Ok(())
        });
    }

    pub fn render_device(&self, id: DeviceId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let Some(device) = hub.index.state.devices.get(&id).cloned() else {
            return vec![];
        };
        let its = hub.index.device(id).into_owned();
        let can_admin = hub.may(Scope::Admin);
        let has_menu = id == hub.device || Some(id) == self.gateway(cx) || can_admin;
        let more = has_menu.then(|| {
            ui::more("device", &self.spots, &self.holes, cx)
                .bg(button_ground(&look(cx)))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    let at = shell.spots.menu("device");
                    shell.show_device_menu(id, at, window, cx)
                }))
        });
        if self.is_a_client(id, cx) {
            return self.render_client(id, &device, &its, more, cx);
        }
        let info = hub.index.workers.get(&id).cloned().unwrap_or_default();
        let (gateway, now) = (self.gateway(cx), meh_client::now_ms());
        let update = self.update_of(id, cx);
        let mut about = vec![];
        if gateway == Some(id) {
            about.push("Your gateway".into());
        }
        if info.tags.contains("windows") {
            about.push("In WSL on a Windows PC".into());
        }
        if its.is == DeviceIs::Offline {
            about.push(devices::since_when(&its, now));
        }
        let report = self.load_of(id);
        if let Some(load) =
            meh_client::load::last_load(&hub.index, id, report.here().map(|its| &**its))
        {
            let cores = formatting::count(load.cores.into(), "core");
            about.push(format!("{cores} and {} of memory", load.memory_in_all()));
        }
        let about = Some(joined(&about)).filter(|about| !about.is_empty());
        let hardware = (device.kind == DeviceKind::Computer).then(|| {
            let words = devices::hardware::in_a_line(&info);
            ui::quiet(words.clone(), cx)
                .id("hardware")
                .truncate()
                .tooltip(ui::tip(words, &self.holes))
        });
        let about = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(about.map(|about| ui::quiet(about, cx)))
            .children(hardware);
        let head = Head::new(device.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .about(about);
        let head = match more {
            Some(more) => head.action(more),
            None => head,
        };
        let mut content = vec![head.render()];
        content.extend(self.moves_the_gateway(id, cx));
        let waiting = self.what_needs_you(id, &info, &its, &update, cx);
        content.extend((!waiting.is_empty()).then(|| group(waiting)));
        content.extend(self.render_load(id, cx));
        content.extend(self.render_threads(id, cx));
        if can_admin {
            content.push(group(self.device_settings(id, &device, &info, cx)));
        }
        if gateway == Some(id) {
            content.push(self.render_addresses(device.gateway.as_ref(), cx));
        }
        if can_admin && let Some(row) = self.update_row(id, &update, cx) {
            content.push(section("Updates", [row]));
        }
        content.extend(self.render_cleaned_up(id, cx));
        let versions = devices::versions(&info);
        if !versions.is_empty() {
            let versions = ui::quiet(versions, cx).text_size(ui::text::NOTE);
            content.push(versions.text_color(look(cx).faint).into_any_element());
        }
        content
    }

    fn what_needs_you(
        &self,
        id: DeviceId,
        info: &WorkerInfo,
        its: &DeviceState,
        update: &UpdateState,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let open = self.asks_here(cx).into_iter().filter(|it| it.device == id);
        let mut rows: Vec<_> = open.map(|it| self.ask_row(it, cx)).collect();
        if let Some(suspended) = self.suspended(id, cx) {
            rows.push(self.suspended_row(id, suspended, cx));
        } else if its.is == DeviceIs::Offline && self.where_the_gateway_moves(id, cx).is_none() {
            let row = match self.hub.read(cx).place_here(id) {
                Some(_) => {
                    Row::new("It's on this computer").detail("Reinstalls mehd if it's missing.")
                }
                None => Row::new("Is it turned on?")
                    .detail("Setting it up again keeps its existing threads."),
            };
            rows.push(row.control(self.way_back(id, cx)).render(cx));
        }
        for problem in &its.problems {
            rows.push(failed(capital(problem), cx).render(cx));
        }
        if self.has_failed_to_update(id, update, cx) {
            let act = self.sign(id, update, cx).and_then(|sign| sign.act);
            let button = act.map(|act| self.update_button(id, act, cx));
            let row = failed(self.what_it_waits_for(update, cx), cx);
            rows.push(row.show_some(button).render(cx));
        }
        if devices::cant_update(update) {
            let why = self.what_it_waits_for(update, cx);
            rows.push(Row::new(CANT_UPDATE).detail(why).render(cx));
        }
        if let Some(words) = info.to_stay_on.clone().filter(|_| its.is_there()) {
            rows.push(Row::new("Keep it on").detail(words).render(cx));
        }
        let uses_sandboxes = self.hub.read(cx).index.state.uses_sandboxes_on(id);
        let why = info.sandbox_unavailable_reason();
        if let Some(why) = why.filter(|_| uses_sandboxes && its.is_there()) {
            let copy = why.command.clone().map(|command| {
                self.copy_button("allows-sandboxes", "Copy command", cx)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.copy("allows-sandboxes", command.clone(), cx);
                    }))
            });
            let row = Row::new("Can't run sandboxes yet").detail(sentence(&why.reason));
            rows.push(row.show_some(copy).render(cx));
        }
        rows
    }

    fn device_settings(
        &self,
        id: DeviceId,
        device: &Device,
        info: &WorkerInfo,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let on = !device.no_threads;
        let words = match (on, self.hub.read(cx).index.running_on(id)) {
            (true, _) => "",
            (false, 0) => "Doesn't run threads",
            (false, _) => "No new threads. Running threads will finish.",
        };
        let switch = ui::switch("runs", "Run threads", on, cx).on_click(cx.listener(
            move |shell, _, _, cx| {
                shell.change(
                    Change::DeviceThreads {
                        device: id,
                        on: !on,
                    },
                    cx,
                )
            },
        ));
        let runs = Row::new("Run threads").detail(words).control(switch);
        let own = self.hub.read(cx).index.tags_by_itself(id);
        let tags = self.render_tags(id, &device.name, &own, &device.tags, cx);
        let name = div()
            .text_size(ui::text::CONTROL)
            .font_weight(FontWeight::MEDIUM)
            .child("Tags");
        let tags = panel()
            .min_h(px(52.))
            .justify_between()
            .id("tags")
            .child(name)
            .child(tags);
        let mut rows = vec![runs.render(cx)];
        if on {
            rows.push(self.agent_limit_row(id, device, cx));
            rows.push(self.habitat_row(HabitatOf::Device(id), cx));
        }
        rows.extend([self.group_row(Grouped::Device(id), cx), tags]);
        rows.extend(self.clones_row(id, info, cx));
        rows
    }

    fn render_addresses(&self, its: Option<&Gateway>, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let ours = hub.link.as_ref().and_then(|link| link.address());
        let reach = hub.reach();
        let mut rows: Vec<_> = its
            .into_iter()
            .flat_map(|its| its.addresses.iter().map(move |address| (its, address)))
            .map(|(its, address)| {
                let detail = match reach {
                    _ if its.on_a_vpn.contains(address) => "VPN, reachable from anywhere",
                    Reachability::OnlyItsPc => "Only from this PC",
                    Reachability::OnlyItself => "Only from the device itself",
                    _ if its.only_lead_out.contains(address) => "VPN",
                    Reachability::ItsNetwork | Reachability::Anywhere => "Local network",
                };
                let row = Row::new(address.trim_end_matches(":7433").to_owned()).detail(detail);
                match ours.as_ref() == Some(address) {
                    true => row.state("Used by this app", cx),
                    false => row,
                }
            })
            .collect();
        let missing = match reach {
            Reachability::Anywhere => None,
            Reachability::ItsNetwork => Some((
                "Local network only",
                "With Tailscale, you can reach it from anywhere.",
            )),
            Reachability::OnlyItsPc => Some((
                "Other computers can't connect",
                "It's in WSL. Install Tailscale in it, or move the gateway to a device that stays on.",
            )),
            Reachability::OnlyItself => Some(("Other devices can't connect", ISNT_ON_A_NETWORK)),
        };
        if let Some((title, detail)) = missing {
            let row = Row::new(title).detail(detail);
            rows.insert(0, row.control(ui::get_tailscale(cx)));
        }
        section(
            "Network addresses",
            rows.into_iter().map(|row| row.render(cx)),
        )
    }

    fn listed_clients(&self, cx: &App) -> Vec<DeviceId> {
        let hub = self.hub.read(cx);
        let gateway = self.gateway(cx);
        let mut apps: Vec<_> = hub.index.state.devices.iter().collect();
        apps.retain(|(id, _)| Some(**id) != gateway && devices::is_client(&hub.index, **id));
        apps.sort_by_key(|(id, device)| (**id != hub.device, device.name.to_lowercase()));
        apps.into_iter().map(|(id, _)| *id).collect()
    }

    fn render_clients(
        &self,
        search: &super::search::Search,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let mut apps = self.listed_clients(cx);
        apps.retain(|id| {
            let device = &hub.index.state.devices[id];
            let kind = devices::client_kind_label(device.kind);
            let system = hub
                .index
                .apps
                .get(id)
                .map(|info| devices::system_name(&info.system))
                .filter(|system| !system.is_empty());
            search.finds(&device.name, &[Some(kind), system])
        });
        let rows: Vec<_> = apps
            .into_iter()
            .enumerate()
            .filter_map(|(at, id)| self.app_row(at, id, cx))
            .collect();
        (!rows.is_empty()).then(|| section("Clients", rows))
    }

    fn update_row(
        &self,
        id: DeviceId,
        update: &UpdateState,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if self.has_failed_to_update(id, update, cx) || devices::cant_update(update) {
            return None;
        }
        let sign = self.sign(id, update, cx);
        let still = sign.as_ref().filter(|sign| sign.act.is_none());
        let words = match still {
            Some(sign) => sign.words.clone(),
            None => self.what_it_waits_for(update, cx),
        };
        if sign.is_none() && words.is_empty() {
            return None;
        }
        let row = Row::new("meh").detail(joined(&[words]));
        let row = match sign {
            Some(Sign { act: Some(act), .. }) => row.control(self.update_button(id, act, cx)),
            Some(sign) => row.show(self.sign_icon(id, sign, cx)),
            None => row,
        };
        Some(row.render(cx))
    }

    fn update_button(&self, id: DeviceId, act: Act, cx: &Context<Self>) -> Stateful<Div> {
        let words = match act {
            Act::TryAgain => "Try again",
            Act::Update => "Update",
        };
        let key = SharedString::from(format!("update-{id}"));
        ui::button(key, words, Weight::Plain, cx).on_click(self.starts_update(id, cx))
    }

    pub fn update_devices(&self, devices: Vec<DeviceId>, cx: &mut Context<Self>) {
        self.hub
            .update(cx, |hub, cx| hub.update_devices(devices, cx));
    }

    fn render_tags(
        &self,
        id: DeviceId,
        name: &str,
        automatic: &BTreeSet<String>,
        yours: &BTreeSet<String>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let own = yours.difference(automatic).enumerate().map(|(n, word)| {
            let tag = word.clone();
            ui::tag(word.clone(), true, cx).pr(px(3.)).child(
                ui::tag_off(("remove-tag", n), format!("Remove {word} from {name}"), cx).on_click(
                    cx.listener(move |shell, _, _, cx| {
                        shell.change(
                            Change::DeviceTag {
                                device: id,
                                tag: tag.clone(),
                                on: false,
                            },
                            cx,
                        );
                    }),
                ),
            )
        });
        let (title, has) = (format!("Add a tag to {name}"), automatic.clone());
        let add =
            ui::add_tag("add-tag", "Add", cx).on_click(cx.listener(move |shell, _, window, cx| {
                let automatic = has.clone();
                shell.ask_for(
                    title.clone(),
                    "",
                    "Add tag",
                    move |shell, typed, _, cx| {
                        let tag = placement::tag(&typed).map_err(|why| sentence(&why))?;
                        if automatic.contains(&tag) {
                            return Err(format!("It's already tagged {tag}."));
                        }
                        shell.change(
                            Change::DeviceTag {
                                device: id,
                                tag,
                                on: true,
                            },
                            cx,
                        );
                        Ok(())
                    },
                    window,
                    cx,
                );
            }));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .children(
                automatic
                    .iter()
                    .map(|word| ui::tag(word.clone(), false, cx)),
            )
            .children(own)
            .child(add)
            .into_any_element()
    }

    pub(crate) fn move_check_failed(
        &mut self,
        error: &meh_link::client::ClientError,
        stops: &ThreadStops,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let why = self.hub.read(cx).why(error);
        let stopped = stops.stopped();
        let asked = stops.accepted();
        self.dismiss(window, cx);
        self.failed(move_check_failed_message(&stopped, &asked), &why, cx);
        cx.notify();
    }

    fn move_gateway(
        &mut self,
        to: DeviceId,
        name: String,
        stops: ThreadStops,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let gateway = link.paired().gateway;
        let opened_before = self.opened;
        self.hub.update(cx, |hub, cx| {
            (hub.moves_to, hub.cancels_move) = (Some(to), false);
            cx.notify();
        });
        let asked = gateway_migration::move_gateway(&link, to, name.clone());
        cx.spawn_in(window, async move |shell, cx| {
            let moved = asked.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                let was_cancelled = shell.hub.update(cx, |hub, cx| {
                    hub.moves_to = None;
                    cx.notify();
                    hub.cancels_move
                });
                let Err(error) = moved else { return };
                if was_cancelled {
                    return;
                }
                let blocked = error.blocked_by().to_vec();
                let stopped = stops.stopped();
                if !blocked.is_empty() {
                    let still_ours = shell.over.is_none()
                        && shell.opened == opened_before
                        && shell
                            .hub
                            .read(cx)
                            .link
                            .as_ref()
                            .map(|link| link.paired().gateway)
                            == Some(gateway);
                    if still_ours {
                        let notice = stops.has_checked().then(|| started_notice(blocked.len()));
                        shell.show_move_dialog(
                            to,
                            name,
                            stops,
                            MovePrompt {
                                blockers: blocked,
                                notice,
                            },
                            window,
                            cx,
                        );
                    } else {
                        let why = shell.hub.read(cx).why(&error);
                        shell.failed(move_failed_message(&stopped), &why, cx);
                    }
                    return;
                }
                let why = shell.hub.read(cx).why(&error);
                shell.failed(move_failed_message(&stopped), &why, cx);
            });
        })
        .detach();
    }

    fn confirm_move(
        &mut self,
        to: DeviceId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stops = ThreadStops::default();
        let opened =
            self.show_move_dialog(to, name, stops.clone(), MovePrompt::default(), window, cx);
        let Some(link) = self.link(cx) else { return };
        let query = move_blocker_query(to);
        let task = cx.spawn_in(window, async move |shell, cx| {
            let answer = query(link).await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.got_move_blockers(opened, to, stops, answer, window, cx);
            });
        });
        if let Some(Overlay::Dialog(dialog)) = &mut self.over
            && dialog.confirmation.opened == opened
        {
            dialog.blockers_task = Some(task);
        } else {
            drop(task);
        }
    }

    fn got_move_blockers(
        &mut self,
        opened: usize,
        to: DeviceId,
        stops: ThreadStops,
        answer: Result<Vec<BlockingThread>, meh_link::client::ClientError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same = matches!(
            &self.over,
            Some(Overlay::Dialog(dialog)) if dialog.confirmation.opened == opened
        );
        if !same {
            return;
        }
        match answer {
            Err(error) if is_older_gateway(&error) => {}
            Err(error) if is_lost_connection(&error) => {
                let why = self.hub.read(cx).why(&error);
                if let Some(Overlay::Dialog(dialog)) = &mut self.over {
                    dialog.confirmation.trouble = Some(check_failed_message(&why));
                }
                cx.notify();
            }
            Err(error) => {
                let why = self.hub.read(cx).why(&error);
                self.dismiss(window, cx);
                self.failed("Couldn't move your gateway", &why, cx);
                cx.notify();
            }
            Ok(blockers) => {
                stops.mark_checked();
                if blockers.is_empty() {
                    return;
                }
                let Some(Overlay::Dialog(dialog)) = &mut self.over else {
                    return;
                };
                if dialog.confirmation.opened != opened || dialog.stop_threads.is_some() {
                    return;
                }
                stops.update(&blockers, &[]);
                dialog.stop_threads = Some(Box::new(StopThreads::new(
                    stops,
                    move_blocker_query(to),
                    None,
                    "Stop and move",
                )));
                dialog.confirmation.starts_reading();
                cx.notify();
            }
        }
    }

    fn show_move_dialog(
        &mut self,
        to: DeviceId,
        name: String,
        stops: ThreadStops,
        prompt: MovePrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let MovePrompt { blockers, notice } = prompt;
        if !blockers.is_empty() {
            stops.mark_checked();
        }
        stops.update(&blockers, &[]);
        let now = self.hub.read(cx).gateway_name();
        let action = stops.clone();
        let action_name = name.clone();
        self.confirm(
            format!("Make {name} your gateway?"),
            format!(
                "Your clients and other devices connect to {name} instead of {now}, so it has to stay on. Settings, API keys, sign-ins and secrets move there. Threads stay on their current devices."
            ),
            "Make it the gateway",
            then(move |shell, window, cx| {
                shell.move_gateway(to, action_name.clone(), action.clone(), window, cx)
            }),
            window,
            cx,
        );
        let mut opened = 0;
        if let Some(Overlay::Dialog(dialog)) = &mut self.over {
            opened = dialog.confirmation.opened;
            if !blockers.is_empty() {
                dialog.stop_threads = Some(Box::new(StopThreads::new(
                    stops,
                    move_blocker_query(to),
                    notice,
                    "Stop and move",
                )));
                dialog.confirmation.starts_reading();
            }
        }
        opened
    }

    fn move_line(&self, gateway: DeviceId, at: Point<Pixels>, cx: &App) -> Option<Line> {
        let could = devices::could_be_gateway(&self.hub.read(cx).index, gateway)?;
        let title = "Move the gateway…";
        if could.is_empty() {
            let why = "No other device is online. Turn on the device you want to move to.";
            return Some(Line {
                detail: "None online".into(),
                off: true,
                ..Line::new(title, move |shell, _, cx| shell.cant(why, cx))
            });
        }
        Some(Line::new(title, move |shell, window, cx| {
            if let [(to, name)] = &could[..] {
                return shell.confirm_move(*to, name.clone(), window, cx);
            }
            let lines = could.iter().cloned().map(|(to, name)| {
                Line::new(format!("To {name}…"), move |shell, window, cx| {
                    shell.confirm_move(to, name.clone(), window, cx)
                })
            });
            shell.show_menu_of("devices", at, lines.collect(), window, cx);
        }))
    }

    fn show_device_menu(
        &mut self,
        id: DeviceId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let Some(device) = hub.index.state.devices.get(&id) else {
            return;
        };
        let (rename, name) = (device.name.clone(), device.name.clone());
        let gateway = hub.link.as_ref().map(|link| link.paired().gateway);
        let is_gateway = gateway == Some(id);
        let could_be_it = gateway
            .and_then(|gateway| devices::could_be_gateway(&hub.index, gateway))
            .is_some_and(|could| could.iter().any(|(other, _)| *other == id));
        let own = id == hub.device;
        let can_admin = hub.may(Scope::Admin);
        let can_trust_act = hub.is_trusted_admin();
        let mut lines = vec![];
        if can_admin {
            lines.push(Line::new("Rename", move |shell, window, cx| {
                shell.ask_for(
                    "Rename this device",
                    &rename,
                    "Rename",
                    move |shell, name, _, cx| {
                        let of = Named::Device(id);
                        shell.change(Change::Name { of, name }, cx);
                    },
                    window,
                    cx,
                );
            }));
        }
        if is_gateway {
            if can_trust_act {
                lines.extend(self.move_line(id, at, cx));
            }
            lines.push(Line::new(
                "Use another gateway…",
                move |shell, window, cx| shell.use_another_gateway(window, cx),
            ));
        } else if can_trust_act && could_be_it {
            lines.push(Line::new(
                "Make it the gateway…",
                move |shell, window, cx| shell.confirm_move(id, name.clone(), window, cx),
            ));
        }
        let is_suspended = hub.index.device(id).is == DeviceIs::Suspended;
        let can_manage = devices::can_manage_device(&hub.index, hub.device, self.gateway(cx), id);
        if can_manage {
            if is_suspended {
                lines.push(Line::new("Unblock", move |shell, _, cx| {
                    shell.change(resumes(id), cx);
                }));
            } else {
                lines.push(Line::new("Block", move |shell, _, cx| {
                    shell.change(SuspendDevice { device: id }, cx);
                }));
            }
        }
        if own || can_manage {
            lines.push(Line {
                danger: true,
                ..Line::new("Remove…", move |shell, window, cx| {
                    shell.ask_to_remove(id, window, cx)
                })
            });
        }
        let (release, build) = match (own, hub.index.apps.get(&id)) {
            (true, _) => (release::VERSION, Some(BuildNumber::own())),
            (false, Some(info)) => (info.release.as_str(), info.number),
            (false, None) => ("", None),
        };
        let title = || Line::note(release::title_and_build(release, build));
        lines.extend((!release.is_empty()).then(title));
        self.show_menu(at, lines, window, cx);
    }

    #[expect(clippy::disallowed_methods, reason = "this app is gone once it worked")]
    fn ask_to_remove(&mut self, id: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let Some(device) = hub.index.state.devices.get(&id) else {
            return;
        };
        let removal = devices::Removal::of(
            &hub.index,
            hub.device,
            id,
            hub.hosted_here,
            &hub.gateway_name(),
        );
        let is_own = id == hub.device;
        self.confirm_removal(
            format!("Remove {}?", device.name),
            removal.says,
            removal.commands,
            "Remove device",
            then(move |shell, window, cx| {
                if is_own {
                    if let Some(link) = shell.link(cx) {
                        shell.ask_either(
                            link.tell(Leave {}),
                            window,
                            cx,
                            |shell, did, window, cx| match did {
                                Ok(()) => shell.leave_removed(Page::Devices, window, cx),
                                Err(error) => shell.failed("Couldn't remove this app", &error, cx),
                            },
                        );
                    }
                } else {
                    shell.change(RemoveDevice { device: id }, cx);
                    shell.leave_removed(Page::Devices, window, cx);
                }
            }),
            window,
            cx,
        );
    }
}

#[derive(Default)]
struct MovePrompt {
    blockers: Vec<BlockingThread>,
    notice: Option<String>,
}

fn move_blocker_query(to: DeviceId) -> BlockerQuery {
    Rc::new(move |link: Link| {
        Box::pin(async move {
            link.ask(MoveBlockers { to })
                .while_its_wanted()
                .await
                .map(|blockers| blockers.threads)
        })
    })
}

fn is_older_gateway(error: &meh_link::client::ClientError) -> bool {
    match error {
        meh_link::client::ClientError::OlderGateway { .. } => true,
        meh_link::client::ClientError::Refused { code, .. } => code.needs_a_newer_gateway(),
        _ => false,
    }
}

fn move_check_failed_message(stopped: &[BlockingThread], asked: &[BlockingThread]) -> String {
    if asked.is_empty() {
        return move_failed_message(stopped);
    }
    let asked_name = |threads: &[BlockingThread]| match threads {
        [one] if one.title.is_empty() => "a thread".to_owned(),
        [one] => format!("“{}”", one.title),
        several => format!("{} threads", several.len()),
    };
    if stopped.is_empty() {
        return format!(
            "Asked {} to stop, but couldn't move your gateway",
            asked_name(asked)
        );
    }
    let stopped_name = match stopped {
        [one] if one.title.is_empty() => "a thread".to_owned(),
        [one] => format!("“{}”", one.title),
        several => format!("{} threads", several.len()),
    };
    format!(
        "Stopped {stopped_name} and asked {} to stop, but couldn't move your gateway",
        asked_name(asked)
    )
}

fn stopped_message(stopped: &[BlockingThread]) -> String {
    match stopped {
        [one] => match one.title.as_str() {
            "" => "Stopped the thread, but couldn't move your gateway".to_owned(),
            title => format!("Stopped “{title}”, but couldn't move your gateway"),
        },
        several => format!(
            "Stopped {} threads, but couldn't move your gateway",
            several.len()
        ),
    }
}

fn move_failed_message(stopped: &[BlockingThread]) -> String {
    if stopped.is_empty() {
        "Couldn't move your gateway".to_owned()
    } else {
        stopped_message(stopped)
    }
}

fn joined(parts: &[String]) -> String {
    let parts = parts.iter().map(|part| part.trim_end_matches('.'));
    let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
    let words = parts.join(". ");
    match words.contains(". ") {
        true => words + ".",
        false => words,
    }
}

#[cfg(test)]
mod tests {
    use super::joined;
    use std::prelude::v1::test;

    #[test]
    fn a_few_facts_become_sentences_and_one_stays_a_label() {
        let said = |parts: &[&str]| {
            let parts: Vec<_> = parts.iter().map(ToString::to_string).collect();
            joined(&parts)
        };
        assert_eq!(said(&["Gateway", ""]), "Gateway");
        assert_eq!(said(&["", "0.4.4 is out."]), "0.4.4 is out");
        assert_eq!(
            said(&["Gateway", "0.4.4 is out."]),
            "Gateway. 0.4.4 is out."
        );
    }

    #[cfg(target_os = "linux")]
    mod moving;
}
