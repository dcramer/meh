use crate::{
    groups::Grouped,
    hub::Status,
    logos,
    look::look,
    names::Named as _,
    over::{Line, then},
    rows::{Head, Row, group, needs_you, panel, section},
    shell::{At, Shell},
    ui::{self, Ring as _, Weight, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose::{self, Presence},
    devices::{self, Act, Home, Sending, Shows, Sign, Stuck, Update},
    limits::capital,
    sidebar::Page,
    words,
};
use meh_link::{
    api::{WorkerCommand, WorkerInfo},
    client::is_on_a_tailnet,
    pairing::DeviceKind,
    place, release,
    shared::Op,
};
use meh_proto::{id::DeviceId, profile::Harness, thread::Mark};
use std::collections::BTreeSet;

const GITHUB_SIGN_OUT: &str = "gh auth logout --hostname github.com";
const UNINSTALL: &str = "meh setup uninstall";
const FEW: usize = 4;
const ONE_BY_ONE: &str = "Updating one by one. Keep this app open.";
const NOTHING_TO_SEND: &str =
    "It has no mehd to update your devices with. One opened with ./dev run does.";

pub enum Check {
    Looking,
    Done(String),
}

impl Shell {
    pub fn render_devices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let gateway = self.gateway(cx);
        let mut workers: Vec<_> = hub.index.state.devices.iter().collect();
        workers.retain(|(id, device)| {
            Some(**id) != gateway
                && (device.kind == DeviceKind::Computer || hub.index.workers.contains_key(id))
        });
        workers.sort_by_key(|(_, device)| device.name.to_lowercase());
        let workers: Vec<_> = workers.into_iter().map(|(id, _)| *id).collect();
        let homes = devices::by_pc(&hub.index, &workers);
        let is_sending = !hub.updates.wants.is_empty();
        let ours = hub.prefs.tunnels.iter().map(|host| (host.clone(), None));
        let others = hub.prefs.other_tunnels.iter();
        let others = others.map(|other| (other.host.clone(), Some(other.name.clone())));
        let tunnels: Vec<_> = ours.chain(others).collect();
        let add = ui::button("new-device", "Add device", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_computer(window, cx)));
        let head = Head::new("Devices");
        let head = match (is_sending, self.update_all(cx)) {
            (true, _) => {
                let words = ui::quiet(ONE_BY_ONE, cx);
                head.action(words.flex().items_center().min_h(px(28.)))
            }
            (false, Some(all)) => head.action(all),
            (false, None) => head,
        };
        let mut content = vec![head.action(add).render()];
        let first = gateway.and_then(|id| self.device_row(id, None, cx));
        content.push(section("Gateway", first));
        let mut rows = vec![];
        for home in homes {
            match home {
                Home::Device(id) => rows.extend(self.device_row(id, None, cx)),
                Home::Pc { name, systems } => {
                    let is_open = (systems.len() <= FEW) != self.fields.turned.contains(&name);
                    rows.push(self.pc_row(&name, &systems, is_open, cx));
                    if is_open {
                        let its = |id: &DeviceId| self.device_row(*id, Some(&name), cx);
                        rows.extend(systems.iter().filter_map(its).collect::<Vec<_>>());
                    }
                }
            }
        }
        if !rows.is_empty() {
            content.push(section("Also run threads", rows));
        }
        if !tunnels.is_empty() {
            let rows = tunnels.into_iter().enumerate();
            let rows: Vec<_> = rows
                .map(|(at, host)| self.tunnel_row(at, host, cx))
                .collect();
            content.push(section("Connected through SSH", rows));
        }
        content.push(self.render_updates(cx));
        content
    }

    fn update_all(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let workers: Vec<_> = self.hub.read(cx).index.workers.keys().copied().collect();
        let act = |id: DeviceId| {
            let sign = self.sign(id, &self.update_of(id, cx), cx)?;
            Some((id, sign.act.filter(|_| sign.shows == Shows::Ready)?))
        };
        let ready: Vec<_> = workers.into_iter().filter_map(act).collect();
        let is_theirs = |act| matches!(act, Act::Update | Act::TryAgain);
        let (theirs, ours): (Vec<_>, Vec<_>) = ready.iter().partition(|(_, act)| is_theirs(*act));
        let ids = |some: Vec<(DeviceId, Act)>| some.into_iter().map(|(id, _)| id);
        let (theirs, ours): (Vec<_>, Vec<_>) = (ids(theirs).collect(), ids(ours).collect());
        (ready.len() > 1).then(|| {
            ui::button("update-all", "Update all", Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    shell.send_builds(ours.clone(), window, cx);
                    if !theirs.is_empty() {
                        shell.update_devices(theirs.clone(), window, cx);
                    }
                },
            ))
        })
    }

    fn send_builds(
        &mut self,
        to: impl IntoIterator<Item = DeviceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hub.update(cx, |hub, cx| {
            hub.updates.wants.extend(to);
            cx.notify();
        });
        self.send_wanted(window, cx);
    }

    pub fn send_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gateway = self.gateway(cx);
        let hub = self.hub.read(cx);
        if hub.updates.wants.is_empty() || hub.status != Status::Online {
            return;
        }
        let older = devices::older_than_this_app(&hub.index, &hub.updates.carried);
        let ready = |id: &DeviceId| {
            !hub.updates.sending.contains(id)
                && devices::to_send(&hub.index, gateway, *id, &hub.updates.carried).is_some()
        };
        let wants = hub.updates.wants.iter().filter(|id| older.contains(id));
        let wants: BTreeSet<_> = wants.copied().collect();
        let now: Vec<_> = wants.iter().filter(|id| ready(id)).copied().collect();
        if wants != hub.updates.wants {
            self.hub.update(cx, |hub, _| hub.updates.wants = wants);
        }
        for id in now {
            self.send_build(id, window, cx);
        }
    }

    fn pc_row(
        &self,
        name: &str,
        systems: &[DeviceId],
        is_open: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hub = self.hub.read(cx);
        let is_kept = |id: &DeviceId| hub.prefs.awake.iter().any(|it| it.device == *id);
        let is_here = systems.iter().any(is_kept);
        let what = if is_here { "This PC" } else { "Windows PC" };
        let online = |id: &&DeviceId| hub.index.workers.get(id).is_some_and(|it| it.online);
        let online = systems.iter().filter(online).count();
        let needs_you = systems.iter().filter(|id| self.needs_you(**id, cx)).count();
        let is_ready = |id: &&DeviceId| {
            let sign = self.sign(**id, &self.update_of(**id, cx), cx);
            sign.is_some_and(|sign| sign.shows == Shows::Ready)
        };
        let updates = systems.iter().filter(is_ready).count() as u64;
        let state = match (needs_you, online == systems.len()) {
            (0, true) if updates > 0 && !is_open => words::count(updates, "update"),
            (0, true) => String::new(),
            (0, false) => format!("{online} online"),
            (1, _) => "1 needs you".to_owned(),
            (n, _) => format!("{n} need you"),
        };
        let arrow = if is_open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        let pc = name.to_owned();
        panel(cx)
            .id(SharedString::from(format!("pc-{name}")))
            .role(Role::Button)
            .named(name.to_owned())
            .tab_index(0)
            .cursor_pointer()
            .hover(|style| style.bg(look(cx).raise_2))
            .ring(look(cx).focus)
            .min_h(px(60.))
            .child(
                div()
                    .flex()
                    .w(px(20.))
                    .justify_center()
                    .child(ui::icon("system-windows").text_color(look(cx).quiet)),
            )
            .child(
                div()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name.to_owned()),
                    )
                    .child(ui::quiet(
                        format!("{what}, {} WSL systems", systems.len()),
                        cx,
                    )),
            )
            .child(ui::quiet(state, cx))
            .child(ui::icon(arrow).text_color(look(cx).faint))
            .on_click(cx.listener(move |shell, _, _, cx| {
                if !shell.fields.turned.remove(&pc) {
                    shell.fields.turned.insert(pc.clone());
                }
                cx.notify();
            }))
    }

    fn gateway(&self, cx: &App) -> Option<DeviceId> {
        let link = self.hub.read(cx).link.as_ref();
        link.map(|link| link.paired().gateway)
    }

    fn update_of(&self, id: DeviceId, cx: &App) -> Update {
        let hub = self.hub.read(cx);
        let (gateway, now) = (self.gateway(cx), meh_client::now_ms());
        devices::update(&hub.index, gateway, id, &hub.updates.carried, now)
    }

    fn sign(&self, id: DeviceId, update: &Update, cx: &App) -> Option<Sign> {
        let hub = self.hub.read(cx);
        let sending = match hub.updates.sending.contains(&id) {
            true => Some(Sending::Now),
            false => hub
                .updates
                .wants
                .contains(&id)
                .then_some(Sending::InItsTurn),
        };
        devices::sign(update, sending, &hub.device_name(id))
    }

    fn sign_icon(&self, id: DeviceId, sign: Sign, cx: &Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let key = SharedString::from(format!("update-{id}"));
        let (icon, colour) = match sign.shows {
            Shows::Ready => ("circle-arrow-up", look.text),
            Shows::Waiting => ("clock", look.faint),
            Shows::Updating => ("refresh-cw", look.running),
        };
        if let Some(act) = sign.act {
            return ui::icon_button_in(colour, key, icon, sign.words, &self.holes, cx)
                .on_click(self.starts_update(id, act, cx));
        }
        let icon = ui::icon(icon);
        let icon = match sign.shows {
            Shows::Updating => {
                ui::turning(icon, SharedString::from(format!("turning-{id}")), &look)
            }
            _ => icon.text_color(colour).into_any_element(),
        };
        div()
            .id(key)
            .role(Role::Image)
            .named(sign.words.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.))
            .tooltip(ui::tip(sign.words, &self.holes))
            .child(icon)
    }

    fn starts_update(
        &self,
        id: DeviceId,
        act: Act,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let gateway = self.gateway(cx);
        cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            match act {
                Act::Send => shell.send_build(id, window, cx),
                Act::SendAfterTheGateway => {
                    shell.send_builds(gateway.into_iter().chain([id]), window, cx)
                }
                Act::Update | Act::TryAgain => shell.update_devices(vec![id], window, cx),
            }
        })
    }

    fn stuck(&self, id: DeviceId, cx: &App) -> Option<Stuck> {
        let hub = self.hub.read(cx);
        let known = hub.updates.knows_carried;
        known.then(|| devices::stuck(&hub.index, id, &hub.updates.carried))?
    }

    fn needs_github(&self, id: DeviceId, cx: &App) -> bool {
        let index = &self.hub.read(cx).index;
        let is_online = index.workers.get(&id).is_some_and(|info| info.online);
        let known = self.fields.github.get(&id);
        is_online && known.is_some_and(is_signed_out) && devices::uses_github(index)
    }

    pub fn a_device_needs_you(&self, cx: &App) -> bool {
        let mut workers = self.hub.read(cx).index.workers.keys();
        workers.any(|id| self.needs_you(*id, cx))
    }

    fn needs_you(&self, id: DeviceId, cx: &App) -> bool {
        let hub = self.hub.read(cx);
        let update = self.update_of(id, cx);
        let info = hub.index.workers.get(&id);
        let has_problem = info.is_some_and(|info| info.online && !info.problems.is_empty());
        has_problem || update.went_wrong || self.needs_github(id, cx)
    }

    fn running_on(&self, id: DeviceId, cx: &App) -> usize {
        let threads = self.hub.read(cx).index.threads.values();
        let running = threads.filter(|it| it.worker == id && it.summary.is_busy());
        running.count()
    }

    fn device_row(
        &self,
        id: DeviceId,
        pc: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let hub = self.hub.read(cx);
        let device = hub.index.state.devices.get(&id)?.clone();
        let info = hub.index.workers.get(&id).cloned().unwrap_or_default();
        let (gateway, now) = (self.gateway(cx), meh_client::now_ms());
        let update = self.update_of(id, cx);
        let sign = self.sign(id, &update, cx);
        let needs_github = !update.went_wrong && self.needs_github(id, cx);
        let problem = info.problems.first().filter(|_| info.online);
        let mut about = vec![];
        if gateway == Some(id) && devices::is_shut_in(&hub.index, id) {
            about.push("Only this PC can connect to it".to_owned());
        }
        if !info.online {
            about.push(offline(&info, now));
            about.push(update.words.clone());
        } else if let Some(problem) = problem {
            about.push(capital(problem));
        } else if needs_github {
            about.push("GitHub isn't signed in".to_owned());
        } else if update.went_wrong {
            about.push(update.words.clone());
        } else if device.no_threads {
            about.push("Doesn't run threads".to_owned());
        } else if info.to_stay_on.is_some() {
            about.push("Doesn't start by itself after a restart".to_owned());
        }
        let name = pc.map_or_else(
            || device.name.clone(),
            |pc| devices::without_its_pc(&device.name, pc),
        );
        let row = Row::new(name).detail(joined(&about));
        let row = if problem.is_some() || update.went_wrong {
            row.lead(ui::icon("x").text_color(look(cx).failed))
        } else if needs_github {
            row.lead(needs_you(cx))
        } else {
            row.icon(logos::device(hub, id), cx)
        };
        let running = Some(self.running_on(id, cx)).filter(|n| info.online && *n > 0);
        let state = running.map(|n| format!("{n} running"));
        let row = row
            .faint(!info.online)
            .show_some(
                state.map(|words| busy_state(words, SharedString::from(format!("busy-{id}")), cx)),
            )
            .show_some(device.group.map(|group| ui::tag(group, true, cx)));
        let row = match needs_github {
            true => row.control(self.github_button(id, cx)),
            false => row,
        };
        let row = match sign {
            Some(sign) => row.control(self.sign_icon(id, sign, cx)),
            None => row,
        };
        let row = row.opens(
            SharedString::from(format!("device-{id}")),
            cx.listener(move |shell, _, window, cx| shell.go(At::Device(id), window, cx)),
        );
        let row = match pc {
            Some(_) => row.nested(),
            None => row,
        };
        Some(row.render(cx))
    }

    fn app_row(&self, at: usize, id: DeviceId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let hub = self.hub.read(cx);
        let device = hub.index.state.devices.get(&id)?;
        let (name, is_own) = (device.name.clone(), id == hub.device);
        let what = match device.kind {
            DeviceKind::Script => "Script",
            _ => "",
        };
        let icon = logos::device(hub, id);
        let info = hub.index.apps.get(&id).cloned();
        let release = match (is_own, &info) {
            (true, _) => release::VERSION.to_owned(),
            (false, Some(info)) => info.release.clone(),
            (false, None) => String::new(),
        };
        let is_behind = devices::is_old_app(&hub.index, &release);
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
        let row = row.show_some(version(&release, is_behind, cx));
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
            None => "meh looks by itself every 6 hours.".to_owned(),
            Some(Check::Looking) => "Looking".to_owned(),
            Some(Check::Done(words)) => words.clone(),
        };
        let look = ui::button("check", "Check now", Weight::Plain, cx)
            .when(is_looking, |button| button.opacity(0.5))
            .children(crate::names::off(is_looking))
            .on_click(cx.listener(|shell, _, window, cx| shell.look_for_updates(window, cx)));
        let switch = ui::switch("updates", "Update automatically", on, cx).on_click(
            cx.listener(move |shell, _, _, cx| shell.change(Op::AutomaticUpdates { on: !on }, cx)),
        );
        let (words, button) = self.app_update(cx);
        let words = words.or_else(|| {
            let mut workers = self.hub.read(cx).index.workers.keys();
            let has_none = workers.any(|id| self.stuck(*id, cx) == Some(Stuck::NothingToSend));
            has_none.then(|| NOTHING_TO_SEND.to_owned())
        });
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
                .detail("This app, and every device once no turn is running.")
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
        let asked = link.ask_worker::<Option<String>>(gateway, WorkerCommand::LookForUpdate);
        self.ask_either(asked, window, cx, |shell, found, _, cx| {
            let at = words::clock(meh_client::now_ms());
            shell.fields.check = Some(Check::Done(match found {
                Ok(None) => format!("No newer version. Checked at {at}."),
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
        if !info.online {
            about.push(offline(&info, now));
        }
        let more = ui::more("device", &self.spots, &self.holes, cx)
            .bg(look(cx).raise_2)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("device");
                shell.show_device_menu(id, at, window, cx)
            }));
        let about = joined(&about);
        let head = Head::new(device.name.clone()).action(more);
        let head = match about.is_empty() {
            true => head,
            false => head.about(ui::quiet(about, cx).text_size(px(13.))),
        };
        let mut rows = vec![];
        for problem in info.problems.iter().filter(|_| info.online) {
            let mark = ui::icon("x").text_color(look(cx).failed);
            rows.push(Row::new(capital(problem)).lead(mark).render(cx));
        }
        if let Some(words) = info.to_stay_on.clone().filter(|_| info.online) {
            rows.push(Row::new("Keep it on").detail(words).render(cx));
        }
        rows.push(self.group_row(Grouped::Device(id), cx));
        rows.push(self.github_row(id, info.online, cx));
        rows.extend(self.clones_row(id, &info, cx));
        let on = !device.no_threads;
        let still = self.running_on(id, cx);
        let words = match (on, still) {
            (true, _) => String::new(),
            (false, 0) => "Takes no threads".into(),
            (false, _) => "Takes no more threads. The ones running there finish first.".into(),
        };
        let switch = ui::switch("runs", "Run threads", on, cx).on_click(
            cx.listener(move |shell, _, _, cx| shell.change(Op::DeviceThreads { id, on: !on }, cx)),
        );
        let runs = Row::new("Run threads").detail(words).control(switch);
        rows.push(runs.render(cx));
        let tags = self.render_tags(id, &device.name, &info.tags, &device.tags, cx);
        let name = div()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .child("Tags");
        rows.push(
            panel(cx)
                .min_h(px(52.))
                .justify_between()
                .id("tags")
                .child(name)
                .child(tags),
        );
        let mut content = vec![head.render(), group(rows)];
        let versions = self.version_rows(id, &info, &update, cx);
        if !versions.is_empty() {
            content.push(section("Versions", versions));
        }
        if gateway == Some(id) {
            let addresses = device.gateway.map(|its| its.addresses).unwrap_or_default();
            content.push(self.render_addresses(id, addresses, cx));
            content.push(self.render_who_connects(cx));
        }
        content
    }

    fn render_addresses(
        &self,
        id: DeviceId,
        addresses: Vec<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hub = self.hub.read(cx);
        let ours = hub.link.as_ref().and_then(|link| link.address());
        let is_shut_in = devices::is_shut_in(&hub.index, id);
        let mut rows: Vec<_> = addresses
            .iter()
            .map(|address| {
                let detail = match is_on_a_tailnet(address) {
                    true => "On Tailscale, from anywhere",
                    false if is_shut_in => "Only from this PC",
                    false => "On its local network",
                };
                let row = Row::new(address.trim_end_matches(":7433").to_owned()).detail(detail);
                match ours.as_ref() == Some(address) {
                    true => row.state("Used by this app", cx),
                    false => row,
                }
            })
            .collect();
        if is_shut_in {
            let words = "It's in WSL. Install Tailscale in it, or move the gateway to a device that stays on.";
            rows.insert(0, Row::new("Other computers can't connect").detail(words));
        }
        section(
            "Where others reach it",
            rows.into_iter()
                .map(|row| row.render(cx))
                .collect::<Vec<_>>(),
        )
    }

    fn render_who_connects(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn github_row(&self, id: DeviceId, is_online: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = Row::new("GitHub");
        let row = match self.fields.github.get(&id) {
            _ if !is_online => row.state("Offline", cx),
            None => row.state("Asking", cx),
            Some(Ok(who)) => row.state(who.clone(), cx),
            Some(signed_out) if is_signed_out(signed_out) => row
                .show_some(self.needs_github(id, cx).then(|| needs_you(cx)))
                .control(self.github_button(id, cx)),
            Some(Err(why)) => row.detail(capital(why)).control(self.github_button(id, cx)),
        };
        row.render(cx)
    }

    fn github_button(&self, id: DeviceId, cx: &Context<Self>) -> Stateful<Div> {
        let key = SharedString::from(format!("github-{id}"));
        ui::button(key, "Sign in", Weight::Plain, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.sign_in_to_github(id, window, cx)
            },
        ))
    }

    fn version_rows(
        &self,
        id: DeviceId,
        info: &WorkerInfo,
        update: &Update,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let mut rows = vec![];
        if !info.release.is_empty() {
            let sign = self.sign(id, update, cx);
            let still = sign.as_ref().filter(|sign| sign.act.is_none());
            let why = self.stuck(id, cx).map(|why| why.words().to_owned());
            let words = still.map(|sign| sign.words.clone()).or(why);
            let words = words.unwrap_or_else(|| update.words.clone());
            let row = Row::new("meh").detail(joined(&[release::title(&info.release), words]));
            let row = match sign {
                Some(Sign { act: Some(act), .. }) => {
                    row.control(self.update_button(id, act, update.starts_itself, cx))
                }
                Some(sign) => row.show(self.sign_icon(id, sign, cx)),
                None => row,
            };
            rows.push(row.render(cx));
        }
        let hub = self.hub.read(cx);
        let device = hub.device_name(id);
        let its = hub.index.state.devices.get(&id);
        let mehs_copies = its.map(|its| its.mehs_copies.clone()).unwrap_or_default();
        for of in Harness::ALL {
            let Some(about) = info.versions.get(of.name()) else {
                continue;
            };
            for line in devices::agent_lines(of.name(), about, mehs_copies.contains(&of)) {
                let row = Row::new(line.name).detail(line.words);
                let row = match line.update {
                    Some(command) => {
                        row.control(copy_update(rows.len(), command, device.clone(), cx))
                    }
                    None => row,
                };
                let row = match line.can_choose {
                    true => row.control(self.copy_picker(id, of, line.whose, cx)),
                    false => row.state(line.whose, cx),
                };
                rows.push(row.render(cx));
            }
        }
        rows
    }

    fn copy_picker(
        &self,
        id: DeviceId,
        harness: Harness,
        whose: &'static str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let key = SharedString::from(format!("copy-{}", harness.name()));
        ui::select(key.clone(), None, whose, &self.spots, cx)
            .named(format!("{}: {whose}", harness.name()))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let updates_itself = !shell.hub.read(cx).index.state.no_updates;
                let lines = devices::copies(updates_itself).map(|(mehs_copy, words, detail)| {
                    let op = Op::DeviceAgent {
                        id,
                        harness,
                        mehs_copy,
                    };
                    Line {
                        on: words == whose,
                        detail: detail.to_owned(),
                        ..Line::new(words, move |shell, _, cx| shell.change(op.clone(), cx))
                    }
                });
                let at = shell.spots.menu(key.clone());
                shell.show_menu(at, lines.into(), window, cx)
            }))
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

    fn send_build(&mut self, id: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let gateway = self.gateway(cx);
        let hub = self.hub.read(cx);
        let carried = devices::to_send(&hub.index, gateway, id, &hub.updates.carried);
        let (Some(carried), Some(link)) = (carried.cloned(), self.link(cx)) else {
            return;
        };
        let asked = link.send_build(id, carried);
        self.set_sending(id, true, cx);
        self.ask_either(asked, window, cx, move |shell, sent, _, cx| {
            shell.set_sending(id, false, cx);
            let name = shell.hub.read(cx).device_name(id);
            let is_one_of_many = shell.hub.update(cx, |hub, _| hub.updates.wants.remove(&id));
            match sent {
                Ok(()) if is_one_of_many => {}
                Ok(()) => {
                    let words = format!("{name} has it, and starts it when nothing is running.");
                    shell.toast(words, None, cx);
                }
                Err(error) => {
                    if gateway == Some(id) {
                        shell.hub.update(cx, |hub, _| hub.updates.wants.clear());
                    }
                    shell.toast(format!("Couldn't update {name}: {error}."), None, cx);
                }
            }
        });
    }

    fn set_sending(&self, id: DeviceId, on: bool, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            match on {
                true => hub.updates.sending.insert(id),
                false => hub.updates.sending.remove(&id),
            };
            cx.notify();
        });
    }

    pub fn update_devices(
        &mut self,
        ids: Vec<DeviceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let running = ids.iter().map(|id| self.running_on(*id, cx));
        let running = running.sum::<usize>() as u64;
        if running == 0 {
            return self.start_new_versions(&ids, window, cx);
        }
        let hub = self.hub.read(cx);
        let names: Vec<_> = ids.iter().map(|id| hub.device_name(*id)).collect();
        let (verb, turns) = match running {
            1 => ("is", "its turn"),
            _ => ("are", "their turns"),
        };
        self.confirm(
            format!("Update {} now?", words::all(&names)),
            format!(
                "{} {verb} running there. This stops {turns}. Send a message to go on from there.",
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
        let Some(link) = self.link(cx) else { return };
        for id in ids {
            let name = self.hub.read(cx).device_name(*id);
            let asked = link.ask_worker::<()>(*id, WorkerCommand::Update);
            self.ask(asked, window, cx, move |shell, (), _, cx| {
                shell.toast(format!("{name} is starting its new version."), None, cx);
            });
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
                    .hover(|style| style.bg(look(cx).raise_2))
                    .ring(look(cx).focus)
                    .child(ui::icon("x").size(px(11.)).text_color(look(cx).quiet))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.change(
                            Op::DeviceTag {
                                id,
                                tag: tag.clone(),
                                on: false,
                            },
                            cx,
                        );
                    })),
            )
        });
        let (title, has) = (
            format!("Add a tag to {name}"),
            (automatic.clone(), name.to_owned()),
        );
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
                let (automatic, name) = has.clone();
                shell.ask_for(
                    title.clone(),
                    "",
                    "Add tag",
                    move |shell, typed, _, cx| match place::tag(&typed) {
                        Ok(tag) if automatic.contains(&tag) => {
                            shell.toast(format!("{name} is tagged {tag} already."), None, cx)
                        }
                        Ok(tag) => shell.change(Op::DeviceTag { id, tag, on: true }, cx),
                        Err(why) => shell.toast(sentence(&why), None, cx),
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
        self.toast(format!("Moving your gateway to {name}…"), None, cx);
        let asked = link.move_gateway(to, name);
        self.ask_either(asked, window, cx, |shell, moved, _, cx| {
            if let Err(error) = moved {
                shell.toast(sentence(&error), None, cx);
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
            return self.toast(words, None, cx);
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
                ..Line::new(title, move |shell, _, cx| shell.toast(why, None, cx))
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
            shell.show_menu(at, lines.collect(), window, cx);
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
                    shell.change(Op::DeviceName { id, name }, cx);
                },
                window,
                cx,
            );
        })];
        if let Some(Ok(_)) = self.fields.github.get(&id) {
            lines.push(Line::new(
                "Sign in to GitHub again",
                move |shell, window, cx| shell.sign_in_to_github(id, window, cx),
            ));
        }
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
        if !is_gateway {
            let what = if own {
                "This app forgets your threads and has to be set up again. The threads carry on."
                    .to_owned()
            } else if device.kind == DeviceKind::App {
                "It's cut off right away. You can add it again later.".to_owned()
            } else {
                "It's cut off right away, and forgets the keys your gateway lent it. You can add it again later. meh stays on it, with its threads and its own sign-ins. To sign out and remove meh there too, run these on it, in this order:"
                    .to_owned()
            };
            let mut sign_outs = vec![];
            if device.kind == DeviceKind::Computer {
                sign_outs = compose::sign_outs_on(&hub.index, id);
                sign_outs.push(("GitHub".to_owned(), GITHUB_SIGN_OUT.to_owned()));
                sign_outs.push(("meh".to_owned(), UNINSTALL.to_owned()));
            }
            lines.push(Line {
                danger: true,
                ..Line::new("Remove…", move |shell, window, cx| {
                    shell.confirm_removal(
                        format!("Remove {name}?"),
                        what.clone(),
                        sign_outs.clone(),
                        "Remove device",
                        then(move |shell, window, cx| {
                            shell.change(Op::DeviceGone { id }, cx);
                            shell.leave_removed(Page::Devices, window, cx);
                        }),
                        window,
                        cx,
                    );
                })
            });
        }
        self.show_menu(at, lines, window, cx);
    }

    pub fn ask_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let workers = self.hub.read(cx).index.workers.iter();
        for worker in workers
            .filter(|(_, info)| info.online)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
        {
            self.ask_who_on_github(&link, worker, window, cx);
        }
    }

    pub fn remove_agent(&mut self, harness: Harness, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        self.hub.update(cx, |hub, cx| {
            for (worker, info) in &hub.index.workers {
                let can = info.online && info.installing.is_some();
                if can && compose::presence(info, harness) != Presence::Absent {
                    let off = WorkerCommand::UseAgent { harness, on: false };
                    hub.report(link.ask_worker::<()>(*worker, off), cx);
                }
            }
        });
    }

    pub fn ask_who_on_github(
        &mut self,
        link: &meh_client::link::Link,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = link.ask_worker::<String>(worker, WorkerCommand::WhoOnGitHub);
        self.ask_either(asked, window, cx, move |shell, who, _, _| {
            drop(shell.fields.github.insert(worker, who))
        });
    }
}

fn is_signed_out(known: &Result<String, String>) -> bool {
    matches!(known, Err(why) if why.contains("isn't signed in"))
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

fn busy_state(words: String, id: impl Into<ElementId>, cx: &App) -> Div {
    let look = look(cx);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.))
        .child(ui::mark(Mark::Running, id, &look))
        .child(ui::quiet(words, cx))
}

fn copy_update(at: usize, command: String, device: String, cx: &Context<Shell>) -> Stateful<Div> {
    ui::button(
        ("copy-update", at),
        "Copy update command",
        Weight::Plain,
        cx,
    )
    .on_click(cx.listener(move |shell, _, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
        shell.toast(format!("Copied “{command}”. Run it on {device}."), None, cx);
    }))
}

fn version(release: &str, is_behind: bool, cx: &App) -> Option<Div> {
    (!release.is_empty()).then(|| {
        let words = ui::quiet(release::name(release), cx).flex_none();
        words.when(is_behind, |words| words.text_color(look(cx).text))
    })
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
