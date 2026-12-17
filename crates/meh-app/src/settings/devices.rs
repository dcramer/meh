mod day;
mod list;
mod load;

use crate::{
    groups::Grouped,
    hub::Status,
    logos,
    look::look,
    names::Named as _,
    over::{Line, then},
    rows::{Head, Row, failed, group, needs_you, panel, section},
    shell::Shell,
    ui::{self, Ring as _, Weight, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose::{self, Presence},
    devices::{self, Act, Sending, Shows, Sign, Stuck, Update},
    limits::capital,
    sidebar::Page,
    words,
};
use meh_link::{
    api::{WorkerCommand, WorkerInfo},
    client::is_on_a_tailnet,
    load::Short,
    pairing::DeviceKind,
    place, release,
    shared::{Device, Op},
};
use meh_proto::{id::DeviceId, profile::Harness};
use std::collections::BTreeSet;

pub use day::Measure;

const UNINSTALL: &str = "meh setup uninstall";
const ONE_BY_ONE: &str = "Updating one by one. Keep this app open.";
const NOTHING_TO_SEND: &str =
    "It has no mehd to update your devices with. One opened with ./dev run does.";

pub enum Check {
    Looking,
    Done(String),
}

impl Shell {
    pub fn render_devices(&self, width: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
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
        content.push(self.device_list(width, cx));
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
            false if hub.updates.is_asked(id) => Some(Sending::Asked),
            false => hub
                .updates
                .wants
                .contains(&id)
                .then_some(Sending::InItsTurn),
        };
        devices::sign(update, sending, &hub.device_name(id))
    }

    fn has_failed_to_update(&self, id: DeviceId, update: &Update, cx: &App) -> bool {
        let is_trying_again = |sign: Sign| sign.act.is_none();
        update.went_wrong && !self.sign(id, update, cx).is_some_and(is_trying_again)
    }

    fn sign_icon(&self, id: DeviceId, sign: Sign, cx: &Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let key = SharedString::from(format!("update-{id}-{}", sign.words));
        let (icon, colour) = match sign.shows {
            Shows::Ready => ("circle-arrow-up", look.text),
            Shows::Waiting => ("clock", look.faint),
            Shows::Updating => ("refresh-cw", look.quiet),
        };
        if let Some(act) = sign.act {
            return ui::icon_button_in(colour, key, icon, sign.words, &self.holes, cx)
                .on_click(self.starts_update(id, act, cx));
        }
        let icon = ui::icon(icon);
        let icon = match sign.shows {
            Shows::Updating => ui::turning(
                icon,
                SharedString::from(format!("turning-{id}")),
                look.quiet,
            ),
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

    fn moves_the_gateway(&self, id: DeviceId, cx: &App) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let to = hub.moves_to?;
        let words = if to == id {
            "Becoming your gateway".to_owned()
        } else if self.gateway(cx) == Some(id) {
            format!("Moving the gateway to {}", hub.device_name(to))
        } else {
            return None;
        };
        Some(ui::busy(words, cx))
    }

    fn needs_github(&self, id: DeviceId, cx: &App) -> bool {
        let index = &self.hub.read(cx).index;
        self.gateway(cx) == Some(id) && devices::needs_github(index)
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
        let load = hub.index.loads.get(&id);
        let has_low_disk = load.is_some_and(|load| load.is_short_of(Short::Disk));
        has_problem || has_low_disk || update.went_wrong || self.needs_github(id, cx)
    }

    fn running_on(&self, id: DeviceId, cx: &App) -> usize {
        let threads = self.hub.read(cx).index.threads.values();
        let running = threads.filter(|it| it.worker == id && it.summary.is_busy());
        running.count()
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
        if let Some(load) = hub.index.loads.get(&id) {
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
            false => head.about(ui::quiet(about, cx).text_size(px(13.))),
        };
        let mut content = vec![head.render()];
        content.extend(self.moves_the_gateway(id, cx));
        let waiting = self.what_needs_you(id, &info, &update, cx);
        content.extend((!waiting.is_empty()).then(|| group(waiting)));
        content.extend(self.render_load(id, &info, cx));
        content.extend(self.render_heaviest(id, cx));
        content.push(group(self.device_settings(id, &device, &info, cx)));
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

    fn what_needs_you(
        &self,
        id: DeviceId,
        info: &WorkerInfo,
        update: &Update,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let mut rows = vec![];
        for problem in info.problems.iter().filter(|_| info.online) {
            rows.push(failed(capital(problem), cx).render(cx));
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
        if self.needs_github(id, cx) {
            rows.push(self.github_row(cx));
        }
        if let Some(words) = info.to_stay_on.clone().filter(|_| info.online) {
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
            (false, 0) => "Takes no threads",
            (false, _) => "Takes no more threads. The ones running there finish first.",
        };
        let switch = ui::switch("runs", "Run threads", on, cx).on_click(
            cx.listener(move |shell, _, _, cx| shell.change(Op::DeviceThreads { id, on: !on }, cx)),
        );
        let runs = Row::new("Run threads").detail(words).control(switch);
        let tags = self.render_tags(id, &device.name, &info.tags, &device.tags, cx);
        let name = div()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .child("Tags");
        let tags = panel(cx)
            .min_h(px(52.))
            .justify_between()
            .id("tags")
            .child(name)
            .child(tags);
        let mut rows = vec![
            runs.render(cx),
            self.group_row(Grouped::Device(id), cx),
            tags,
        ];
        rows.extend(self.clones_row(id, info, cx));
        if self.gateway(cx) == Some(id) && !self.needs_github(id, cx) {
            rows.push(self.github_row(cx));
        }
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

    fn github_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let index = &self.hub.read(cx).index;
        let row = Row::new("GitHub").detail("To follow, open and merge pull requests");
        let row = match index
            .github
            .who
            .clone()
            .filter(|_| index.github.is_signed_in())
        {
            Some(who) => {
                let leave = ui::button("github", "Sign out", Weight::Plain, cx).on_click(
                    cx.listener(|shell, _, window, cx| shell.confirm_leaving_github(window, cx)),
                );
                row.state(who, cx)
                    .control(leave.named("Sign out of GitHub"))
            }
            None => {
                let sign_in = ui::button("github", "Sign in", Weight::Plain, cx).on_click(
                    cx.listener(|shell, _, window, cx| shell.sign_in_to_github(window, cx)),
                );
                row.show_some(devices::needs_github(index).then(|| needs_you(cx)))
                    .control(sign_in.named("Sign in to GitHub"))
            }
        };
        row.render(cx)
    }

    fn confirm_leaving_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let what = "meh stops following pull requests, and agents can't open them. To end its access \
                    too, revoke meh on GitHub, under Settings, Applications.";
        let leave = then(|shell, _, cx| {
            if let Some(link) = shell.link(cx) {
                let asked = link.leave_github();
                shell.hub.update(cx, |hub, cx| hub.report(asked, cx));
            }
        });
        self.confirm("Sign out of GitHub?", what, "Sign out", leave, window, cx);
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
            let has_failed = self.has_failed_to_update(id, update, cx);
            let sign = self.sign(id, update, cx).filter(|_| !has_failed);
            let still = sign.as_ref().filter(|sign| sign.act.is_none());
            let why = self.stuck(id, cx).map(|why| why.words().to_owned());
            let words = still.map(|sign| sign.words.clone()).or(why);
            let words = words.unwrap_or_else(|| match has_failed {
                true => String::new(),
                false => update.words.clone(),
            });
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
        let its = hub.index.state.devices.get(&id);
        let mehs_copies = its.map(|its| its.mehs_copies.clone()).unwrap_or_default();
        for of in Harness::ALL {
            let Some(about) = info.versions.get(of.name()) else {
                continue;
            };
            for line in devices::agent_lines(of.name(), about, mehs_copies.contains(&of)) {
                let row = Row::new(line.name).detail(line.words);
                let row = match line.update {
                    Some(command) => row.control(self.copy_update(rows.len(), command, cx)),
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

    fn copy_update(&self, at: usize, command: String, cx: &Context<Self>) -> Stateful<Div> {
        let key = SharedString::from(format!("copy-update-{at}"));
        self.copy_button(key.clone(), "Copy update command", cx)
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.copy(key.clone(), command.clone(), cx);
            }))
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
            shell.hub.update(cx, |hub, _| hub.updates.wants.remove(&id));
            if let Err(error) = sent {
                if gateway == Some(id) {
                    shell.hub.update(cx, |hub, _| hub.updates.wants.clear());
                }
                let name = shell.hub.read(cx).device_name(id);
                shell.failed(format!("Couldn't update {name}: {error}."), cx);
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
            let id = *id;
            let asked = link.ask_worker::<()>(id, WorkerCommand::Update);
            self.hub.update(cx, |hub, cx| hub.asked_to_start(id, cx));
            self.ask_either(asked, window, cx, move |shell, started, _, cx| {
                if let Err(why) = started {
                    let name = shell.hub.read(cx).device_name(id);
                    shell.hub.update(cx, |hub, cx| hub.didnt_start(id, cx));
                    shell.failed(format!("Couldn't update {name}. {}", sentence(&why)), cx);
                }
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
                            return Err(format!("It's tagged {tag} already."));
                        }
                        shell.change(Op::DeviceTag { id, tag, on: true }, cx);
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
        let asked = link.move_gateway(to, name);
        self.ask_either(asked, window, cx, |shell, moved, _, cx| {
            shell.hub.update(cx, |hub, cx| {
                hub.moves_to = None;
                cx.notify();
            });
            if let Err(error) = moved {
                shell.failed(sentence(&error), cx);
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
            return self.mention(words, cx);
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
                ..Line::new(title, move |shell, _, cx| shell.mention(why, cx))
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
