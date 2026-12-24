mod agent_limit;
mod channel;
mod client;
mod day;
mod disk;
mod list;
mod load;
mod threads;

use crate::{
    groups::Grouped,
    logos,
    look::{button_ground, look},
    names::Named as _,
    over::{Line, then},
    rows::{Head, Row, failed, group, panel, section},
    settings::habitat::HabitatOf,
    shell::{At, Shell},
    ui::{self, Ring as _, Weight, sentence},
    update_ring,
    updates::Standing,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::acts::LooksForUpdates;
use meh_client::{
    asks::{self, About, Answer, Ask},
    compose,
    devices::{self, Act, Shows, Sign},
    found,
    limits::capital,
    reach::{ISNT_ON_A_NETWORK, Reach},
    sidebar::Page,
    words,
};
use meh_desktop::moving;
use meh_link::{
    api::{
        WorkerInfo,
        devices::{DeviceIs, DeviceState},
        members::{RemoveDevice, ResumeDevice, SettleQuestion, SuspendDevice},
        moving::CancelMove,
        settings::{Change, Named},
        updates::{Of, UpdateState},
    },
    concern::{Concern, Suspended},
    pairing::DeviceKind,
    place,
    release::{self, BuildNumber, Channel},
    shared::{Device, Gateway},
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, time::Instant};

pub use threads::Manages;

const UNINSTALL: &str = "meh setup uninstall";
const DAY: u64 = 24 * 60 * 60;

pub enum Check {
    Looking,
    Done(String),
}

const CANT_UPDATE: &str = "Can't update";

pub fn is_slow(name: &str) -> String {
    format!("This is slower than usual. {name} is still starting.")
}

fn resumes(device: DeviceId) -> ResumeDevice {
    let since_ms = None;
    ResumeDevice { device, since_ms }
}

impl Shell {
    pub fn render_devices(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let listed = self.listed_devices(cx);
        let search = self.search_page(Page::Devices, listed.len(), window, cx);
        let add = ui::button("new-device", "Add device", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_computer(window, cx)));
        let head = Head::new("Devices");
        let head = match self.update_all(cx) {
            Some(all) => head.action(all),
            None => head,
        };
        let mut content = vec![head.action(add).render()];
        let list = self.device_list(listed, &search, self.room_on_a_page(window), cx);
        content.extend(self.render_asks_here(cx));
        content.extend(search.field);
        content.push(list);
        content.push(self.render_clients(cx));
        content.push(self.render_updates(cx));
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
            false => asks::run_nothing(&self.hub.read(cx).index),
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
        let is_outdated = about == About::Concern(Concern::Outdated);
        let waits = self.what_it_waits_for(&update, cx);
        let detail = if is_outdated && update.can.is_none() && !waits.is_empty() {
            waits
        } else {
            asks::detail(&hub.index, &ask, meh_client::now_ms())
        };
        let row = Row::new(hub.ask_line(about, &[id]))
            .icon(logos::device(hub, id), cx)
            .detail(detail);
        let answers = self.answers_to(&ask, cx);
        row.control(div().flex().gap(px(8.)).children(answers))
            .render(cx)
    }

    pub(crate) fn answers_to(&self, ask: &Ask, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let (id, about) = (ask.device, ask.about);
        let update = self.update_of(id, cx);
        ask.answers
            .iter()
            .copied()
            .filter_map(|answer| {
                if answer == Answer::Update {
                    let act = update.can?;
                    return Some(self.update_button(id, act, cx));
                }
                let key = format!("{answer:?}-{}", ask.tag());
                let label = asks::label(answer, about);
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
        let resume = ui::button("resume", "Resume", Weight::Plain, cx)
            .on_click(cx.listener(move |shell, _, _, cx| shell.change(resumes(id), cx)));
        let is_copied = suspended.why == Some(Concern::CopiedKey);
        let remove = is_copied.then(|| {
            ui::button("suspended-remove", "Remove…", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.ask_to_remove(id, window, cx)),
            )
        });
        let controls = div().flex().gap(px(8.)).child(resume).children(remove);
        let since = words::when(suspended.since_ms, meh_client::now_ms());
        Row::new(format!("Suspended since {since}"))
            .detail(asks::why_suspended(&suspended))
            .control(controls)
            .render(cx)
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
        let its = self.hub.read(cx).index.state.devices.get(&id);
        its.is_some_and(|its| matches!(its.kind, DeviceKind::Phone | DeviceKind::Script))
    }

    fn gateway(&self, cx: &App) -> Option<DeviceId> {
        let link = self.hub.read(cx).link.as_ref();
        link.map(|link| link.paired().gateway)
    }

    fn update_of(&self, id: DeviceId, cx: &App) -> UpdateState {
        self.hub.read(cx).index.update_of(id).unwrap_or_default()
    }

    fn what_it_waits_for(&self, update: &UpdateState, cx: &App) -> String {
        devices::what_it_waits_for(&self.hub.read(cx).index, update, meh_client::now_ms())
    }

    fn sign(&self, id: DeviceId, update: &UpdateState, cx: &App) -> Option<Sign> {
        let hub = self.hub.read(cx);
        if hub.index.has_updated(&Of::Device { device: id }) {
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
                    let words = format!("Move cancelled. {still} is still your gateway.");
                    shell.done_unseen(words, cx);
                }
                Err(error) => {
                    shell.hub.update(cx, |hub, _| hub.cancels_move = false);
                    shell.failed("Couldn't cancel the move", &error, cx);
                }
            },
        );
    }

    pub fn a_device_needs_you(&self, cx: &App) -> bool {
        let hub = self.hub.read(cx);
        let (index, own) = (&hub.index, hub.device);
        let may_answer = index.may_answer.contains(&own);
        let is_for_others =
            |id: &DeviceId| !may_answer && index.questions.iter().any(|its| its.device == *id);
        let mut devices = index.state.devices.keys();
        devices.any(|id| index.device(*id).needs_you && !is_for_others(id))
            || !may_answer && !self.asks(cx).is_empty()
    }

    fn suspended(&self, id: DeviceId, cx: &App) -> Option<Suspended> {
        let devices = &self.hub.read(cx).index.state.devices;
        devices.get(&id)?.suspended
    }

    fn running_on(&self, id: DeviceId, cx: &App) -> usize {
        let threads = self.hub.read(cx).index.threads.values();
        let running = threads.filter(|it| it.worker == id && it.status.is_running);
        running.count()
    }

    fn app_row(&self, at: usize, id: DeviceId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let hub = self.hub.read(cx);
        let device = hub.index.state.devices.get(&id)?;
        let (name, is_own) = (device.name.clone(), id == hub.device);
        let its = hub.index.device(id);
        let has_a_page = !its.switches.is_empty();
        let is_suspended = its.is == DeviceIs::Suspended;
        let what = match device.kind {
            _ if is_suspended => "Suspended",
            DeviceKind::Script => "Script",
            _ => "",
        };
        let icon = logos::device(hub, id);
        let is_known = hub.index.apps.contains_key(&id) && !is_suspended;
        let seen = is_known.then(|| devices::seen(&its, meh_client::now_ms()));
        let more = ui::more(("app", at), &self.spots, &self.holes, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                let at = shell.spots.menu(("app", at));
                shell.show_device_menu(id, at, window, cx)
            },
        ));
        let row = Row::new(name).icon(icon, cx);
        let row = if is_own {
            row.detail("This app")
        } else {
            row.detail(joined(&[what.to_owned(), seen.unwrap_or_default()]))
        };
        let row = row.control(more);
        let row = match has_a_page {
            true => row.opens(
                SharedString::from(format!("client-{id}")),
                cx.listener(move |shell, _, window, cx| shell.go(At::Device(id), window, cx)),
            ),
            false => row,
        };
        Some(row.render(cx))
    }

    fn render_updates(&self, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let on = !hub.index.state.no_updates;
        let is_own_build = hub.updates.standing == Standing::BuiltFromSource;
        let on_own_builds = hub.index.state.followed_channel() == Channel::Dev;
        let is_looking = matches!(self.fields.check, Some(Check::Looking));
        let said = match &self.fields.check {
            None => "meh also checks by itself.".to_owned(),
            Some(Check::Looking) => "Looking".to_owned(),
            Some(Check::Done(words)) => words.clone(),
        };
        let look = ui::button("check", "Check now", Weight::Plain, cx)
            .when(is_looking, |button| button.opacity(0.5))
            .children(crate::names::off(is_looking))
            .on_click(cx.listener(|shell, _, window, cx| shell.look_for_updates(window, cx)));
        let switch = ui::switch("updates", "Update automatically", on, cx).on_click(cx.listener(
            move |shell, _, _, cx| shell.change(Change::AutomaticUpdates { on: !on }, cx),
        ));
        let behind = format!(
            "A device {} days behind takes no new work until it's updated.",
            release::MAY_BE_BEHIND.as_secs() / DAY
        );
        let (words, button) = self.app_update(cx);
        let own = words.map(|words| {
            let row = Row::new("This app").detail(words);
            match button {
                Some(button) => row.control(button),
                None => row,
            }
        });
        let rows = [
            Row::new("Check for updates").detail(said).control(look),
            Row::new("Update automatically")
                .detail(match on {
                    true if on_own_builds => {
                        "Your agents and skills. meh itself updates when you install a build."
                    }
                    true if is_own_build => {
                        "Your agents, extensions and skills, and each device. You built this app, so updating it is on you."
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
        if matches!(self.fields.check, Some(Check::Looking)) {
            return;
        }
        self.fields.check = Some(Check::Looking);
        self.hub.update(cx, |hub, cx| hub.check_for_update(cx));
        self.does_then(LooksForUpdates, window, cx, |shell, found, _, cx| {
            let at = words::clock(meh_client::now_ms());
            shell.fields.check = found.map(|found| {
                Check::Done(match found {
                    Ok(found) => {
                        let said = found::said(&shell.hub.read(cx).index, &found);
                        format!("{said}. Checked at {at}.")
                    }
                    Err(why) => sentence(&why.words()),
                })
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
        if self.is_a_client(id, cx) {
            return self.render_client(id, &device, &its, cx);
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
            let cores = words::count(load.cores.into(), "core");
            about.push(format!("{cores} and {} of memory", load.memory_in_all()));
        }
        let more = ui::more("device", &self.spots, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("device");
                shell.show_device_menu(id, at, window, cx)
            }));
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
            .about(about)
            .action(more);
        let mut content = vec![head.render()];
        content.extend(self.moves_the_gateway(id, cx));
        let waiting = self.what_needs_you(id, &info, &its, &update, cx);
        content.extend((!waiting.is_empty()).then(|| group(waiting)));
        content.extend(self.render_load(id, cx));
        content.extend(self.render_threads(id, cx));
        content.push(group(self.device_settings(id, &device, &info, cx)));
        if gateway == Some(id) {
            content.push(self.render_addresses(device.gateway.as_ref(), cx));
        }
        if let Some(row) = self.update_row(id, &update, cx) {
            content.push(section("Updates", [row]));
        }
        content.extend(self.render_cleaned_up(id, cx));
        let versions = devices::versions(&info);
        if !versions.is_empty() {
            let versions = ui::quiet(versions, cx).text_size(px(12.));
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
                Some(_) => Row::new("It's on this computer").detail("Puts mehd back if it's gone."),
                None => Row::new("Is it turned on?")
                    .detail("Setting it up again keeps the threads that are still on it."),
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
            rows.push(match button {
                Some(button) => row.control(button).render(cx),
                None => row.render(cx),
            });
        }
        if devices::cant_update(update) {
            let why = self.what_it_waits_for(update, cx);
            rows.push(Row::new(CANT_UPDATE).detail(why).render(cx));
        }
        if let Some(words) = info.to_stay_on.clone().filter(|_| its.is_there()) {
            rows.push(Row::new("Keep it on").detail(words).render(cx));
        }
        let uses_sandboxes = self.hub.read(cx).index.state.uses_sandboxes_on(id);
        let why = info.why_no_sandboxes();
        if let Some(why) = why.filter(|_| uses_sandboxes && its.is_there()) {
            let copy = why.command.clone().map(|command| {
                self.copy_button("allows-sandboxes", "Copy command", cx)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.copy("allows-sandboxes", command.clone(), cx);
                    }))
            });
            let row = Row::new("Can't run sandboxes yet").detail(sentence(&why.why));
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
        let words = match (on, self.running_on(id, cx)) {
            (true, _) => "",
            (false, 0) => "Doesn't run threads",
            (false, _) => "No new threads. The ones already running get to finish.",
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
            .text_size(ui::CONTROL)
            .font_weight(FontWeight::MEDIUM)
            .child("Tags");
        let tags = panel(cx)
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
                    _ if its.on_a_vpn.contains(address) => "On a VPN, from anywhere",
                    Reach::OnlyItsPc => "Only from this PC",
                    Reach::OnlyItself => "Only from itself",
                    _ if its.only_lead_out.contains(address) => "On a VPN",
                    Reach::ItsNetwork | Reach::Anywhere => "On its local network",
                };
                let row = Row::new(address.trim_end_matches(":7433").to_owned()).detail(detail);
                match ours.as_ref() == Some(address) {
                    true => row.state("Used by this app", cx),
                    false => row,
                }
            })
            .collect();
        let missing = match reach {
            Reach::Anywhere => None,
            Reach::ItsNetwork => Some((
                "Only on its network",
                "With Tailscale, you can reach it from anywhere.",
            )),
            Reach::OnlyItsPc => Some((
                "Other computers can't connect",
                "It's in WSL. Install Tailscale in it, or move the gateway to a device that stays on.",
            )),
            Reach::OnlyItself => Some(("Other devices can't connect", ISNT_ON_A_NETWORK)),
        };
        if let Some((title, detail)) = missing {
            let row = Row::new(title).detail(detail);
            rows.insert(0, row.control(ui::get_tailscale(cx)));
        }
        section(
            "How others reach it",
            rows.into_iter()
                .map(|row| row.render(cx))
                .collect::<Vec<_>>(),
        )
    }

    fn render_clients(&self, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let mut apps: Vec<_> = hub.index.state.devices.iter().collect();
        apps.retain(|(id, device)| {
            device.kind != DeviceKind::Computer && !hub.index.workers.contains_key(id)
        });
        apps.sort_by_key(|(id, device)| (**id != hub.device, device.name.to_lowercase()));
        let apps: Vec<_> = apps.into_iter().map(|(id, _)| *id).collect();
        let rows = apps.into_iter().enumerate();
        let rows: Vec<_> = rows
            .filter_map(|(at, id)| self.app_row(at, id, cx))
            .collect();
        section("Clients", rows)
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
        if !devices.is_empty() {
            self.hub
                .update(cx, |hub, cx| hub.update_devices(devices, cx));
        }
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
                div()
                    .id(("remove-tag", n))
                    .role(Role::Button)
                    .named(format!("Remove {word} from {name}"))
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(15.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|style| style.bg(button_ground(&look(cx))))
                    .ring(look(cx).focus)
                    .child(ui::icon("x").size(px(11.)).text_color(look(cx).quiet))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.change(
                            Change::DeviceTag {
                                device: id,
                                tag: tag.clone(),
                                on: false,
                            },
                            cx,
                        );
                    })),
            )
        });
        let (title, has) = (format!("Add a tag to {name}"), automatic.clone());
        let add = ui::button("add-tag", "Add", Weight::Quiet, cx)
            .h(px(20.))
            .px(px(7.))
            .rounded(px(5.))
            .text_size(px(12.))
            .text_color(look(cx).faint)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let automatic = has.clone();
                shell.ask_for(
                    title.clone(),
                    "",
                    "Add tag",
                    move |shell, typed, _, cx| {
                        let tag = place::tag(&typed).map_err(|why| sentence(&why))?;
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

    fn move_gateway(
        &mut self,
        to: DeviceId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        self.hub.update(cx, |hub, cx| {
            (hub.moves_to, hub.cancels_move) = (Some(to), false);
            cx.notify();
        });
        let asked = moving::move_gateway(&link, to, name);
        self.ask_either(asked, window, cx, |shell, moved, _, cx| {
            let was_cancelled = shell.hub.update(cx, |hub, cx| {
                hub.moves_to = None;
                cx.notify();
                hub.cancels_move
            });
            if let Err(error) = moved
                && !was_cancelled
            {
                shell.failed("Couldn't move your gateway", &error, cx);
            }
        });
    }

    fn confirm_move(
        &mut self,
        to: DeviceId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let now = hub.gateway_name();
        self.confirm(
            format!("Make {name} your gateway?"),
            format!(
                "Your clients and other devices connect to {name} instead of {now}, so it has to stay on. What {now} keeps for them moves there: settings, API keys, sign-ins and secrets. Threads stay where they are."
            ),
            "Make it the gateway",
            then(move |shell, window, cx| shell.move_gateway(to, name.clone(), window, cx)),
            window,
            cx,
        );
    }

    fn move_line(&self, gateway: DeviceId, at: Point<Pixels>, cx: &App) -> Option<Line> {
        let could = devices::could_be_gateway(&self.hub.read(cx).index, gateway)?;
        let title = "Move the gateway…";
        if could.is_empty() {
            let why = "No other device is online. Turn on the one it should move to.";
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
        let mut lines = vec![Line::new("Rename", move |shell, window, cx| {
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
        })];
        if is_gateway {
            lines.extend(self.move_line(id, at, cx));
            lines.push(Line::new(
                "Use another gateway…",
                move |shell, window, cx| shell.use_another_gateway(window, cx),
            ));
        } else if could_be_it {
            let name = name.clone();
            lines.push(Line::new(
                "Make it the gateway…",
                move |shell, window, cx| shell.confirm_move(id, name.clone(), window, cx),
            ));
        }
        let is_suspended = hub.index.device(id).is == DeviceIs::Suspended;
        if is_suspended {
            lines.push(Line::new("Resume", move |shell, _, cx| {
                shell.change(resumes(id), cx);
            }));
        } else if !is_gateway && !own {
            lines.push(Line::new("Suspend", move |shell, _, cx| {
                shell.change(SuspendDevice { device: id }, cx);
            }));
        }
        if !is_gateway {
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

    fn ask_to_remove(&mut self, id: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let Some(device) = hub.index.state.devices.get(&id) else {
            return;
        };
        let has_another = hub.index.may_answer.iter().any(|app| *app != id);
        let is_only_one = !has_another && !hub.hosted_here;
        let needs_a_code = format!(
            "This app forgets your threads and has to be set up again. The threads carry on. It's your only app, so you'll need a link from {}. Run this there:",
            hub.gateway_name()
        );
        let what = if id == hub.device && is_only_one {
            &needs_a_code
        } else if id == hub.device {
            "This app forgets your threads and has to be set up again. The threads carry on."
        } else if device.kind != DeviceKind::Computer {
            "It's cut off right away. You can add it again later."
        } else {
            "It's cut off right away, and forgets the keys your gateway lent it. You can add it again later. meh stays on it, with its threads and its own sign-ins. To sign out and remove meh there too, run these on it, in this order:"
        };
        let mut sign_outs = vec![];
        if id == hub.device && is_only_one {
            sign_outs.push(("meh".to_owned(), "meh setup code".to_owned()));
        }
        if device.kind == DeviceKind::Computer {
            sign_outs = compose::sign_outs_on(&hub.index, id);
            sign_outs.push(("meh".to_owned(), UNINSTALL.to_owned()));
        }
        self.confirm_removal(
            format!("Remove {}?", device.name),
            what,
            sign_outs,
            "Remove device",
            then(move |shell, window, cx| {
                shell.change(RemoveDevice { device: id }, cx);
                shell.leave_removed(Page::Devices, window, cx);
            }),
            window,
            cx,
        );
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
}
