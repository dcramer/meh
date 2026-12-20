mod agent_limit;
mod day;
mod list;
mod load;

use crate::{
    groups::Grouped,
    hub::{Hub, HubEvent},
    logos,
    look::look,
    names::Named as _,
    over::{Line, then},
    rows::{Head, Row, failed, group, panel, section},
    shell::Shell,
    ui::{self, Ring as _, Weight, sentence},
    update_ring::{self, Along},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    asks::{self, About, Answer, Ask},
    board::Problem,
    compose,
    devices::{self, Act, Sending, Shows, Sign, Update},
    limits::capital,
    reach::Reach,
    sidebar::Page,
    words,
};
use meh_desktop::{moving, newer};
use meh_link::{
    api::{
        WorkerInfo, for_worker,
        members::{RemoveDevice, ResumeDevice, SettleQuestion, SuspendDevice},
        settings::{Change, Named},
    },
    client::is_on_a_tailnet,
    concern::{Concern, Suspended},
    load::Short,
    pairing::DeviceKind,
    place, release,
    shared::Device,
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, time::Instant};

pub use day::Measure;

const UNINSTALL: &str = "meh setup uninstall";

pub enum Check {
    Looking,
    Done(String),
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
        let hub = self.hub.read(cx);
        let ours = hub.prefs.tunnels.iter().map(|host| (host.clone(), None));
        let others = hub.prefs.other_tunnels.iter();
        let others = others.map(|other| (other.host.clone(), Some(other.name.clone())));
        let tunnels: Vec<_> = ours.chain(others).collect();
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
        if !tunnels.is_empty() {
            let rows = tunnels.into_iter().enumerate();
            let rows: Vec<_> = rows
                .map(|(at, host)| self.tunnel_row(at, host, cx))
                .collect();
            content.push(section("Connected over SSH", rows));
        }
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

    fn render_asks_here(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.asks(cx).into_iter();
        let rows: Vec<_> = all.map(|open| self.ask_row(open, cx)).collect();
        (!rows.is_empty()).then(|| section("Needs you", rows))
    }

    fn ask_row(&self, ask: Ask, cx: &mut Context<Self>) -> Stateful<Div> {
        let hub = self.hub.read(cx);
        let (id, about) = (ask.device, ask.about);
        let update = self.update_of(id, cx);
        let is_outdated = about == About::Concern(Concern::Outdated);
        let detail = if is_outdated && update.act.is_none() && !update.words.is_empty() {
            update.words.clone()
        } else {
            asks::detail(&hub.index, &ask, meh_client::now_ms())
        };
        let row = Row::new(hub.ask_line(about, &[id]))
            .icon(logos::device(hub, id), cx)
            .detail(detail);
        let answers = ask.answers.iter().copied();
        let answers: Vec<_> = answers
            .filter_map(|answer| {
                if answer == Answer::Update {
                    let act = update.act?;
                    return Some(self.update_button(id, act, update.starts_itself, cx));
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
            .collect();
        row.control(div().flex().gap(px(8.)).children(answers))
            .render(cx)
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
        let act = |id: DeviceId| {
            let sign = self.sign(id, &self.update_of(id, cx), cx)?;
            Some((id, sign.act.filter(|_| sign.shows == Shows::Ready)?))
        };
        let ready: Vec<_> = workers.into_iter().filter_map(act).collect();
        let sends = ready.iter().any(|(_, act)| *act == Act::Send);
        let theirs = ready.iter().filter(|(_, act)| *act != Act::Send);
        let theirs: Vec<_> = theirs.map(|(id, _)| *id).collect();
        (ready.len() > 1).then(|| {
            ui::button("update-all", "Update all", Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    if sends {
                        shell.hub.update(cx, Hub::update_from_here);
                    }
                    shell.update_devices(theirs.clone(), window, cx);
                },
            ))
        })
    }

    fn gateway(&self, cx: &App) -> Option<DeviceId> {
        let link = self.hub.read(cx).link.as_ref();
        link.map(|link| link.paired().gateway)
    }

    fn update_of(&self, id: DeviceId, cx: &App) -> Update {
        let hub = self.hub.read(cx);
        let (gateway, now) = (self.gateway(cx), meh_client::now_ms());
        newer::update(&hub.index, gateway, id, &hub.updates.carried, now)
    }

    fn sign(&self, id: DeviceId, update: &Update, cx: &App) -> Option<Sign> {
        let hub = self.hub.read(cx);
        if hub.updates.trials.passed_at(id, Instant::now()).is_some() {
            return Some(Sign::updated());
        }
        let asked = hub.updates.is_asked(id).then_some(Sending::Asked);
        let is_sent_here = hub.index.handouts.is_none() && self.gateway(cx) == Some(id);
        let sent = hub.updates.giving.sent().filter(|_| is_sent_here);
        let sending = sent.map(Sending::Now).or(asked);
        devices::sign(update, sending, &hub.device_name(id))
    }

    fn has_failed_to_update(&self, id: DeviceId, update: &Update, cx: &App) -> bool {
        let is_trying_again = |sign: Sign| sign.act.is_none();
        update.went_wrong && !self.sign(id, update, cx).is_some_and(is_trying_again)
    }

    fn sign_icon(&self, id: DeviceId, sign: Sign, cx: &Context<Self>) -> Stateful<Div> {
        let (trials, now) = (&self.hub.read(cx).updates.trials, Instant::now());
        let along = Along {
            proven: trials.share(id, now),
            passed_at: trials.passed_at(id, now),
        };
        let ring = update_ring::draw(sign.shows, along, format!("ring-{id}"), cx);
        if let Some(act) = sign.act {
            let key = SharedString::from(format!("start-{id}"));
            return ui::icon_button_with(ring, key, sign.words, &self.holes, cx)
                .on_click(self.starts_update(id, act, cx));
        }
        let key = SharedString::from(format!("updating-{id}"));
        update_ring::still(ring, key, sign.words, &self.holes)
    }

    fn starts_update(
        &self,
        id: DeviceId,
        act: Act,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            match act {
                Act::Send => shell.hub.update(cx, Hub::update_from_here),
                Act::Update | Act::TryAgain => shell.update_devices(vec![id], window, cx),
            }
        })
    }

    fn moves_the_gateway(&self, id: DeviceId, cx: &App) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let to = hub.moves_to?;
        let words = if to == id {
            "Taking over as your gateway".to_owned()
        } else if self.gateway(cx) == Some(id) {
            format!("Moving the gateway to {}", hub.device_name(to))
        } else {
            return None;
        };
        Some(ui::busy(words, cx))
    }

    pub fn a_device_needs_you(&self, cx: &App) -> bool {
        let mut workers = self.hub.read(cx).index.workers.keys();
        workers.any(|id| self.needs_you(*id, cx)) || !self.asks(cx).is_empty()
    }

    fn needs_you(&self, id: DeviceId, cx: &App) -> bool {
        let hub = self.hub.read(cx);
        let update = self.update_of(id, cx);
        let info = hub.index.workers.get(&id);
        let has_problem =
            info.is_some_and(|info| !info.is_away() && info.all_problems().next().is_some());
        let load = hub.index.loads.get(&id);
        let has_low_disk = load.is_some_and(|load| load.is_short_of(Short::Disk));
        has_problem || has_low_disk || update.went_wrong
    }

    fn suspended(&self, id: DeviceId, cx: &App) -> Option<Suspended> {
        let devices = &self.hub.read(cx).index.state.devices;
        devices.get(&id)?.suspended
    }

    fn running_on(&self, id: DeviceId, cx: &App) -> usize {
        let threads = self.hub.read(cx).index.threads.values();
        let running = threads.filter(|it| it.worker == id && it.summary.now().is_running());
        running.count()
    }

    fn app_row(&self, at: usize, id: DeviceId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let hub = self.hub.read(cx);
        let device = hub.index.state.devices.get(&id)?;
        let (name, is_own) = (device.name.clone(), id == hub.device);
        let what = match device.kind {
            _ if device.suspended.is_some() => "Suspended",
            DeviceKind::Script => "Script",
            _ => "",
        };
        let icon = logos::device(hub, id);
        let info = hub.index.apps.get(&id).cloned();
        let info = info.filter(|_| device.suspended.is_none());
        let seen = info.map(|info| devices::seen(&info, meh_client::now_ms()));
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
        Some(row.control(more).render(cx))
    }

    fn tunnel_row(
        &self,
        at: usize,
        (host, to): (String, Option<String>),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let stop = host.clone();
        let stop = ui::button(("tunnel", at), "Stop", Weight::Plain, cx).on_click(cx.listener(
            move |shell, _, _, cx| {
                shell.hub.update(cx, |hub, cx| {
                    hub.remember(cx, |prefs| prefs.stop_carrying(&stop));
                    hub.keep_tunnels();
                });
            },
        ));
        let works = "Works while this app is open";
        let detail = match to {
            Some(gateway) => format!("To {gateway}. {works}"),
            None => works.to_owned(),
        };
        Row::new(host).detail(detail).control(stop).render(cx)
    }

    fn render_updates(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = !self.hub.read(cx).index.state.no_updates;
        let is_looking = matches!(self.fields.check, Some(Check::Looking));
        let said = match &self.fields.check {
            None => "meh checks every 6 hours anyway.".to_owned(),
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
                    true => {
                        "This app, meh's extensions, and each device once nothing's running on it."
                    }
                    false => "A device 14 days behind takes no new work until it's updated.",
                })
                .control(switch),
        ];
        section(
            "Updates",
            own.into_iter().chain(rows).map(|row| row.render(cx)),
        )
    }

    fn look_for_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.fields.check, Some(Check::Looking)) {
            return;
        }
        let (Some(link), Some(gateway)) = (self.link(cx), self.gateway(cx)) else {
            return;
        };
        self.fields.check = Some(Check::Looking);
        self.hub.update(cx, |hub, cx| hub.check_for_update(cx));
        let asked = link.ask_worker(gateway, for_worker::LookForUpdate {});
        self.ask_either(asked, window, cx, |shell, found, _, cx| {
            let at = words::clock(meh_client::now_ms());
            shell.fields.check = Some(Check::Done(match found {
                Ok(None) => format!("Nothing new. Checked at {at}."),
                Ok(Some(version)) => format!("{version} is out. Checked at {at}."),
                Err(why) => sentence(&why),
            }));
            cx.notify();
        });
        cx.notify();
    }

    pub fn render_device(&self, id: DeviceId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let Some(device) = hub.index.state.devices.get(&id).cloned() else {
            return vec![];
        };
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
        if self.suspended(id, cx).is_none() && info.is_away() {
            about.push(offline(&info, now));
        }
        if let Some(load) = hub.loads.last_load(&hub.index, id) {
            let cores = words::count(load.cores.into(), "core");
            about.push(format!("{cores} and {} of memory", load.memory_in_all()));
        }
        let more = ui::more("device", &self.spots, &self.holes, cx)
            .bg(look(cx).raise_2)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("device");
                shell.show_device_menu(id, at, window, cx)
            }));
        let about = joined(&about);
        let head = Head::new(device.name.clone())
            .below(self.at, &cx.weak_entity(), cx)
            .action(more);
        let head = match about.is_empty() {
            true => head,
            false => head.about(ui::quiet(about, cx).text_size(ui::CONTROL)),
        };
        let mut content = vec![head.render()];
        content.extend(self.moves_the_gateway(id, cx));
        let waiting = self.what_needs_you(id, &info, &update, cx);
        content.extend((!waiting.is_empty()).then(|| group(waiting)));
        content.extend(self.render_load(id, &info, cx));
        content.extend(self.render_heaviest(id, cx));
        content.push(group(self.device_settings(id, &device, &info, cx)));
        if gateway == Some(id) {
            let addresses = device.gateway.map(|its| its.addresses).unwrap_or_default();
            content.push(self.render_addresses(id, addresses, cx));
        }
        if let Some(row) = self.update_row(id, &update, cx) {
            content.push(section("Updates", [row]));
        }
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
        update: &Update,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let open = self.asks(cx).into_iter().filter(|it| it.device == id);
        let mut rows: Vec<_> = open.map(|it| self.ask_row(it, cx)).collect();
        if let Some(suspended) = self.suspended(id, cx) {
            rows.push(self.suspended_row(id, suspended, cx));
        } else if info.is_away() {
            let row = match self.hub.read(cx).place_here(id) {
                Some(_) => Row::new("It's on this computer").detail("Puts mehd back if it's gone."),
                None => Row::new("Is it turned on?")
                    .detail("Setting it up again keeps the threads that are still on it."),
            };
            rows.push(row.control(self.way_back(id, cx)).render(cx));
        }
        for problem in info.all_problems().filter(|_| !info.is_away()) {
            rows.push(failed(capital(&problem), cx).render(cx));
        }
        if self.has_failed_to_update(id, update, cx) {
            let act = self.sign(id, update, cx).and_then(|sign| sign.act);
            let button = act.map(|act| self.update_button(id, act, false, cx));
            let row = failed(update.words.clone(), cx);
            rows.push(match button {
                Some(button) => row.control(button).render(cx),
                None => row.render(cx),
            });
        }
        if let Some(words) = info.to_stay_on.clone().filter(|_| !info.is_away()) {
            rows.push(Row::new("Keep it on").detail(words).render(cx));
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
        let own = place::own_tags(&self.hub.read(cx).index, id);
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
        rows.extend(on.then(|| self.agent_limit_row(id, device, cx)));
        rows.extend([self.group_row(Grouped::Device(id), cx), tags]);
        rows.extend(self.clones_row(id, info, cx));
        rows
    }

    fn render_addresses(
        &self,
        id: DeviceId,
        addresses: Vec<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hub = self.hub.read(cx);
        let ours = hub.link.as_ref().and_then(|link| link.address());
        let reach = Reach::of(&hub.index, id);
        let mut rows: Vec<_> = addresses
            .iter()
            .map(|address| {
                let detail = match reach {
                    _ if is_on_a_tailnet(address) => "On Tailscale, from anywhere",
                    Reach::OnlyItsPc => "Only from this PC",
                    Reach::OnlyItself => "Only from itself",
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
            Reach::OnlyItself => Some((
                "Other devices can't connect",
                "It isn't on a network. Put it on yours, or on Tailscale.",
            )),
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
        update: &Update,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if self.has_failed_to_update(id, update, cx) {
            return None;
        }
        let sign = self.sign(id, update, cx);
        let still = sign.as_ref().filter(|sign| sign.act.is_none());
        let words = still.map_or_else(|| update.words.clone(), |sign| sign.words.clone());
        if sign.is_none() && words.is_empty() {
            return None;
        }
        let row = Row::new("meh").detail(joined(&[words]));
        let row = match sign {
            Some(Sign { act: Some(act), .. }) => {
                row.control(self.update_button(id, act, update.starts_itself, cx))
            }
            Some(sign) => row.show(self.sign_icon(id, sign, cx)),
            None => row,
        };
        Some(row.render(cx))
    }

    fn update_button(
        &self,
        id: DeviceId,
        act: Act,
        starts_itself: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let words = match act {
            Act::TryAgain => "Try again",
            _ if starts_itself => "Update now",
            _ => "Update",
        };
        let key = SharedString::from(format!("update-{id}"));
        ui::button(key, words, Weight::Plain, cx).on_click(self.starts_update(id, act, cx))
    }

    pub fn update_devices(
        &mut self,
        ids: Vec<DeviceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let starts = ids
            .iter()
            .filter(|id| devices::starts_now(&hub.index, **id));
        let stops: Vec<_> = starts.filter(|id| self.running_on(**id, cx) > 0).collect();
        let running = stops.iter().map(|id| self.running_on(**id, cx));
        let running = running.sum::<usize>() as u64;
        if running == 0 {
            return self.start_new_versions(&ids, window, cx);
        }
        let names: Vec<_> = stops.iter().map(|id| hub.device_name(**id)).collect();
        let (verb, they_stop) = match running {
            1 => ("is", "It stops, and goes"),
            _ => ("are", "They stop, and go"),
        };
        self.confirm(
            format!("Update {} now?", words::all(&names)),
            format!(
                "{} {verb} running there. {they_stop} on after the update.",
                words::count(running, "thread")
            ),
            "Update now",
            then(move |shell, window, cx| shell.start_new_versions(&ids, window, cx)),
            window,
            cx,
        );
    }

    fn start_new_versions(
        &mut self,
        ids: &[DeviceId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx).filter(|_| !ids.is_empty()) else {
            return;
        };
        let gateway_decides = self.hub.read(cx).index.handouts.is_some();
        let asked = link.update_devices(ids.to_vec(), gateway_decides);
        self.hub.update(cx, |hub, cx| {
            ids.iter().for_each(|id| hub.asked_to_start(*id, cx));
        });
        let ids = ids.to_vec();
        self.ask_either(asked, window, cx, move |shell, answers, _, cx| {
            let answers = match answers {
                Ok(answers) => answers,
                Err(why) => {
                    for id in &ids {
                        shell.hub.update(cx, |hub, cx| hub.didnt_start(*id, cx));
                    }
                    let hub = shell.hub.read(cx);
                    let names: Vec<_> = ids.iter().map(|id| hub.device_name(*id)).collect();
                    let what = format!("Couldn't update {}", words::all(&names));
                    return shell.failed(what, &why, cx);
                }
            };
            for (id, answer) in answers {
                let Some(problem) = answer.problem else {
                    continue;
                };
                let name = shell.hub.read(cx).device_name(id);
                shell.hub.update(cx, |hub, cx| {
                    hub.didnt_start(id, cx);
                    cx.emit(HubEvent::Problem(Problem {
                        what: format!("Couldn't update {name}"),
                        why: sentence(&problem),
                        again: None,
                    }));
                });
            }
        });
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
                    .hover(|style| style.bg(look(cx).raise_2))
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
            .border_1()
            .border_dashed()
            .border_color(look(cx).line)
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
            hub.moves_to = Some(to);
            cx.notify();
        });
        let asked = moving::move_gateway(&link, to, name);
        self.ask_either(asked, window, cx, |shell, moved, _, cx| {
            shell.hub.update(cx, |hub, cx| {
                hub.moves_to = None;
                cx.notify();
            });
            if let Err(error) = moved {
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
        let cut_off = devices::cut_off_by(&hub.index, to);
        if !cut_off.is_empty() {
            let names: Vec<_> = cut_off.iter().map(|id| hub.device_name(*id)).collect();
            let words = format!(
                "{name} is in WSL, where only its own PC can connect to it. {} couldn't. Install Tailscale in it first.",
                words::all(&names)
            );
            return self.cant(words, cx);
        }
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
        let is_gateway = hub
            .link
            .as_ref()
            .is_some_and(|link| link.paired().gateway == id);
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
        let info = hub.index.workers.get(&id);
        if is_gateway {
            lines.extend(self.move_line(id, at, cx));
            lines.push(Line::new(
                "Use another gateway…",
                move |shell, window, cx| shell.use_another_gateway(window, cx),
            ));
        } else if info.is_some_and(|info| info.online) {
            let name = name.clone();
            lines.push(Line::new(
                "Make it the gateway…",
                move |shell, window, cx| shell.confirm_move(id, name.clone(), window, cx),
            ));
        }
        let is_suspended = device.suspended.is_some();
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
        let release = match (own, hub.index.apps.get(&id)) {
            (true, _) => release::VERSION,
            (false, Some(info)) => &info.release,
            (false, None) => "",
        };
        lines.extend((!release.is_empty()).then(|| Line::note(release::title(release))));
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

fn offline(info: &WorkerInfo, now: u64) -> String {
    match info.gone_ms {
        Some(ms) => format!("Offline since {}", words::when(ms, now)),
        None => "Offline".into(),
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
