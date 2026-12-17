use crate::{
    first_run::own_name,
    groups::Grouped,
    look::look,
    names::{self, Named as _},
    rows::{self, Row, group},
    setup::{Agents, Pick, Setup, Step, busy, done, failed, field, text, working},
    shell::{At, Shell, sentence},
    ui::{self, Weight},
};
use gpui_kit::{
    component::{input::Input, scroll::ScrollableElement as _},
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{
    devices,
    installer::Installer,
    setup::{self, Joining, LocalError},
    words, wsl,
};
use meh_link::{
    api::NewCode,
    client,
    pairing::Code,
    shared::{Op, Where},
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, time::Duration};

pub const COMPUTER_OR_SERVER: &str = "Another computer or server";
const MANY: usize = 4;
const LATE: Duration = Duration::from_secs(45);

pub struct NewDevice {
    known: BTreeSet<DeviceId>,
    pub joined: Option<DeviceId>,
    pub view: View,
    code: Option<NewCode>,
    own_code: Code,
    systems: Option<Vec<wsl::System>>,
    ticked: BTreeSet<String>,
    is_late: bool,
}

pub enum View {
    Start,
    Command,
    NothingYet,
    Failed(Failed),
    Systems,
    Adding,
}

pub struct Failed {
    pub host: String,
    pub title: String,
    pub why: String,
    pub next: Next,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Command,
    TryAgain,
    Leave,
}

pub struct Added {
    what: Pick,
    stands: Stands,
}

enum Stands {
    Waits,
    Works,
    Joined(DeviceId),
    Failed(String),
}

impl NewDevice {
    fn new(known: BTreeSet<DeviceId>, view: View) -> Self {
        Self {
            known,
            joined: None,
            view,
            code: None,
            own_code: Code::generate(),
            systems: (!wsl::is_here()).then(Vec::new),
            ticked: BTreeSet::new(),
            is_late: false,
        }
    }

    pub fn has_joined(
        &self,
        workers: &std::collections::BTreeMap<DeviceId, meh_link::api::WorkerInfo>,
    ) -> Option<DeviceId> {
        let is_online = |id: &DeviceId| workers.get(id).is_some_and(|info| info.online);
        if self.joined.is_some() || matches!(self.view, View::Adding) {
            return self.joined.filter(is_online);
        }
        let new = |id: &&DeviceId| !self.known.contains(id) && is_online(id);
        workers.keys().find(new).copied()
    }
}

fn name_of(what: &Pick) -> String {
    match what {
        Pick::Here => format!("This {}", own_name()),
        Pick::Wsl(system) => system.clone(),
    }
}

impl Shell {
    pub fn add_computer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let known = index.workers.keys().chain(index.state.devices.keys());
        let known = known.copied().collect();
        let view = match self.is_adding() {
            true => View::Adding,
            false => View::Start,
        };
        let step = Step::Computer(Box::new(NewDevice::new(known, view)));
        self.setup = Some(Setup::new(step, "forge, or you@192.168.1.30", window, cx));
        self.setup_shown(window, cx);
        self.look_for_systems(cx);
    }

    fn look_for_systems(&self, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_ref().filter(|_| wsl::is_here()) else {
            return;
        };
        let id = setup.id;
        let systems = cx.background_spawn(async { wsl::systems() });
        cx.spawn(async move |shell, cx| {
            let systems = systems.await;
            let _ = shell.update(cx, |shell, cx| {
                if let Some(new) = shell.new_device(id) {
                    new.systems = Some(systems);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn new_device(&mut self, id: u64) -> Option<&mut NewDevice> {
        let setup = self.setup.as_mut().filter(|setup| setup.id == id)?;
        match &mut setup.step {
            Step::Computer(new) => Some(new),
            _ => None,
        }
    }

    fn adds_a_device(&self) -> Option<(&Setup, &NewDevice)> {
        let setup = self.setup.as_ref()?;
        match &setup.step {
            Step::Computer(new) => Some((setup, new)),
            _ => None,
        }
    }

    pub fn show_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let is_shut_in = self.hub.read(cx).is_shut_in();
        let Some(setup) = &mut self.setup else { return };
        (setup.trouble, setup.switch_to, setup.waiting) = (None, None, false);
        let id = setup.id;
        let like = match &view {
            View::Command if is_shut_in => "https://…",
            View::NothingYet => "K7Q4M2",
            View::Systems => "Find a system",
            _ => "forge, or you@192.168.1.30",
        };
        let needs_a_code = match &view {
            View::Command => !is_shut_in,
            View::Failed(failed) => failed.next == Next::Command,
            _ => false,
        };
        let shows_a_command = matches!(view, View::Command);
        setup.start_typing(like, window, cx);
        if let Some(new) = self.new_device(id) {
            new.view = view;
        }
        if needs_a_code || shows_a_command {
            self.open_installer(cx);
        }
        if needs_a_code {
            self.fresh_code(window, cx);
        }
        cx.notify();
    }

    pub fn fresh_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(link), Some(setup)) = (self.link(cx), &self.setup) else {
            return;
        };
        let id = setup.id;
        if let Some(new) = self.new_device(id) {
            new.code = None;
        }
        self.ask_either(link.new_code(), window, cx, move |shell, code, _, cx| {
            let Some(new) = shell.new_device(id) else {
                return;
            };
            match code {
                Ok(code) => new.code = Some(code),
                Err(error) => shell.setup_failed(error, cx),
            }
        });
    }

    pub fn new_device_next(&mut self, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        let is_shut_in = self.hub.read(cx).is_shut_in();
        if let Some(setup) = &mut self.setup {
            setup.picked = None;
        }
        let Some((_, new)) = self.adds_a_device() else {
            return;
        };
        let own_code = new.own_code.clone();
        match new.view {
            View::Start if !typed.is_empty() => self.add_typed(typed, window, cx),
            View::NothingYet if !typed.is_empty() => self.accept_code(typed, window, cx),
            View::Command if is_shut_in && !typed.is_empty() => {
                if setup::is_a_command(&typed) {
                    let words = "That's the command. Run it on the other device, then paste the link it prints.";
                    return self.setup_failed(words.into(), cx);
                }
                match client::read_invitation(&typed) {
                    Some((addresses, code)) => {
                        self.pair_in(None, addresses, code.unwrap_or(own_code), cx)
                    }
                    None => self.setup_failed("That isn't a link from meh.".into(), cx),
                }
            }
            _ => {}
        }
    }

    pub fn accept_code(&mut self, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(link), Some(setup)) = (self.link(cx), &mut self.setup) else {
            return;
        };
        setup.waiting = true;
        let id = setup.id;
        self.ask_either(
            link.accept_code(typed),
            window,
            cx,
            move |shell, accepted, _, cx| {
                if shell.setup.as_ref().is_none_or(|setup| setup.id != id) {
                    return;
                }
                match accepted {
                    Ok(()) => {
                        if let Some(setup) = &mut shell.setup {
                            setup.waiting = false;
                        }
                        shell.toast("Code accepted. It joins in a moment.", None, cx);
                    }
                    Err(error) => shell.setup_failed(error, cx),
                }
            },
        );
    }

    pub fn wait_for(&mut self, joined: Option<DeviceId>, cx: &mut Context<Self>) {
        let Some(id) = self.setup.as_ref().map(|setup| setup.id) else {
            return;
        };
        if let Some(new) = self.new_device(id) {
            new.joined = joined;
        }
        cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(LATE).await;
            let _ = shell.update(cx, |shell, cx| {
                if let Some(new) = shell.new_device(id) {
                    new.is_late = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn is_late(&self) -> bool {
        self.adds_a_device().is_some_and(|(_, new)| new.is_late)
    }

    fn is_adding(&self) -> bool {
        let is_going = |added: &Added| matches!(added.stands, Stands::Waits | Stands::Works);
        self.adding.iter().any(is_going)
    }

    fn add_from_here(&mut self, all: Vec<Pick>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_adding() || all.is_empty() {
            return;
        }
        let adding = all.into_iter().map(|what| Added {
            what,
            stands: Stands::Waits,
        });
        self.adding = adding.collect();
        self.show_view(View::Adding, window, cx);
        self.add_the_next(window, cx);
    }

    fn add_the_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waits = |added: &Added| matches!(added.stands, Stands::Waits);
        let Some(at) = self.adding.iter().position(waits) else {
            return self.added_them(cx);
        };
        let what = self.adding[at].what.clone();
        self.adding[at].stands = Stands::Works;
        let Some(link) = self.link(cx) else {
            return self.added(
                at,
                Err("This app isn't connected to your gateway.".into()),
                window,
                cx,
            );
        };
        let gateway = link.paired().gateway;
        self.ask_either(
            link.new_code(),
            window,
            cx,
            move |shell, code, window, cx| {
                let to = match code {
                    Ok(code) => Joining {
                        gateway,
                        code: code.code,
                        addresses: code.addresses,
                    },
                    Err(error) => return shell.added(at, Err(error), window, cx),
                };
                let joining = cx.background_spawn(async move {
                    match what {
                        Pick::Here => setup::join_here(&to).map(|device| (device, None)),
                        Pick::Wsl(system) => {
                            let new = wsl::join(&system, &to)?;
                            Ok::<_, LocalError>((new.device, Some(new)))
                        }
                    }
                });
                cx.spawn_in(window, async move |shell, cx| {
                    let joined = joining.await.map_err(|error| error.to_string());
                    let _ = shell.update_in(cx, |shell, window, cx| {
                        if let Ok((_, Some(new))) = &joined {
                            let new = new.clone();
                            shell
                                .hub
                                .update(cx, |hub, cx| hub.keep_new_one_awake(new, cx));
                        }
                        shell.added(at, joined.map(|(device, _)| device), window, cx);
                    });
                })
                .detach();
            },
        );
        cx.notify();
    }

    fn added(
        &mut self,
        at: usize,
        joined: Result<DeviceId, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.adding[at].stands = match joined {
            Ok(device) => Stands::Joined(device),
            Err(why) => Stands::Failed(sentence(&why)),
        };
        self.add_the_next(window, cx);
        cx.notify();
    }

    fn added_them(&mut self, cx: &mut Context<Self>) {
        let is_shown = self
            .adds_a_device()
            .is_some_and(|(_, new)| matches!(new.view, View::Adding));
        if let ([only], true) = (&self.adding[..], is_shown) {
            if let Stands::Joined(device) = only.stands {
                self.wait_for(Some(device), cx);
                self.hub.update(cx, |_, cx| cx.notify());
            }
            return;
        }
        if is_shown {
            return;
        }
        for added in &self.adding {
            let name = name_of(&added.what);
            let words = match &added.stands {
                Stands::Failed(why) => format!("Couldn't add {name}. {why}"),
                _ => continue,
            };
            return self.toast(words, None, cx);
        }
        let names: Vec<_> = self.adding.iter().map(|it| name_of(&it.what)).collect();
        self.toast(format!("{} added", words::all(&names)), None, cx);
    }

    fn use_own_gateway(&mut self, what: Pick, cx: &mut Context<Self>) {
        if let Some(setup) = &mut self.setup {
            if setup.waiting {
                return;
            }
            (setup.trouble, setup.is_a_device) = (None, true);
            setup.picked = Some(what.clone());
        }
        self.set_up_here(what, cx);
        cx.notify();
    }

    fn systems_to_add(&self, cx: &App) -> Vec<(Pick, bool, bool)> {
        let Some((_, new)) = self.adds_a_device() else {
            return vec![];
        };
        let hub = self.hub.read(cx);
        let is_ours = |id: DeviceId| hub.index.state.devices.contains_key(&id);
        let mut all = vec![];
        if !wsl::is_here() {
            let is_added = setup::worker_here().is_some_and(is_ours);
            all.extend((!is_added).then(|| (Pick::Here, setup::has_a_gateway_here(), true)));
        }
        let known = |name: &str| hub.prefs.awake.iter().find(|it| it.system == name);
        let not_ours = new.systems.iter().flatten().filter(|system| {
            let device = system
                .device
                .or_else(|| known(&system.name).map(|it| it.device));
            !device.is_some_and(is_ours)
        });
        all.extend(not_ours.map(|it| (Pick::Wsl(it.name.clone()), it.gateway, it.is_running)));
        all
    }

    fn render_here(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, new) = self.adds_a_device()?;
        let title = match wsl::is_here() {
            true => "WSL on this PC".to_owned(),
            false => format!("This {}", own_name()),
        };
        let all = self.systems_to_add(cx);
        let rows: Vec<_> = if new.systems.is_none() {
            vec![Row::new("Looking for WSL").render(cx)]
        } else if all.len() >= MANY {
            let how_many = format!("{} systems", all.len());
            let choose = ui::button("choose-systems", "Choose…", Weight::Plain, cx).on_click(
                cx.listener(|shell, _, window, cx| shell.show_view(View::Systems, window, cx)),
            );
            let row = Row::new(how_many).detail("Not added yet");
            vec![row.icon("laptop", cx).control(choose).render(cx)]
        } else {
            all.into_iter()
                .map(|(what, gateway, is_running)| {
                    self.row_from_here(what, gateway, is_running, cx)
                })
                .collect()
        };
        if rows.is_empty() {
            return None;
        }
        let part = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(ui::label(title, cx))
            .child(group(rows));
        Some(part.into_any_element())
    }

    fn row_from_here(
        &self,
        what: Pick,
        gateway: bool,
        is_running: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = match &what {
            Pick::Here => setup::own_name(),
            Pick::Wsl(system) => system.clone(),
        };
        let detail = match (&what, gateway, is_running) {
            (_, true, _) => "A gateway of its own",
            (Pick::Here, ..) => "Threads stop when it sleeps",
            (_, _, false) => "Stopped. Adding it starts it",
            _ => "",
        };
        let key = SharedString::from(format!("add-{name}"));
        let label = match gateway {
            true => "Use it…",
            false => "Add",
        };
        let setup = self.setup.as_ref();
        let waiting = setup.is_some_and(|setup| setup.waiting);
        let is_picked = setup.is_some_and(|setup| setup.picked.as_ref() == Some(&what));
        if waiting && is_picked {
            let row = Row::new(name).detail(detail).icon("laptop", cx);
            return row.show(busy("Connecting", cx)).render(cx);
        }
        let button = ui::button(key, label, Weight::Plain, cx)
            .named(format!("{} {name}", label.trim_end_matches('…')))
            .when(waiting, |button| button.opacity(0.5))
            .children(names::off(waiting))
            .on_click(cx.listener(move |shell, _, window, cx| match gateway {
                _ if waiting => {}
                true => shell.use_own_gateway(what.clone(), cx),
                false => shell.add_from_here(vec![what.clone()], window, cx),
            }));
        let row = Row::new(name).detail(detail).icon("laptop", cx);
        row.control(button).render(cx)
    }

    pub fn render_add_device(&self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let title = "Add a device".to_owned();
        if let Some((title, mut content, buttons)) = self.render_reaching(cx) {
            content.push(self.foot(None, buttons, cx));
            return (title, content);
        }
        if let Some(asks) = self.render_switch(cx) {
            return asks;
        }
        let Some((_, new)) = self.adds_a_device() else {
            return (title, vec![]);
        };
        match &new.view {
            View::Start => (title, self.render_start(cx)),
            View::Command if self.hub.read(cx).is_shut_in() => {
                let title = "Set up your new gateway".to_owned();
                (title, self.render_gateway_command(new, cx))
            }
            View::Command => {
                let title = "Add a device with a command".to_owned();
                let words = "Run this on it. It works on Linux, on a Mac and in WSL.";
                let mut content = vec![text(words, cx).into_any_element()];
                content.extend(self.render_command(new, cx));
                let stuck = ui::button("stuck", "Nothing happening?", Weight::Quiet, cx)
                    .text_color(look(cx).quiet)
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.show_view(View::NothingYet, window, cx)
                    }));
                let back = self.view_button("by-name", "Back", || View::Start, cx);
                content.push(self.foot(Some(stuck.into_any_element()), vec![back], cx));
                (title, content)
            }
            View::NothingYet => (
                "What does it say there?".into(),
                self.render_nothing_yet(cx),
            ),
            View::Failed(failed) => (failed.title.clone(), self.render_failed(new, failed, cx)),
            View::Systems => ("WSL on this PC".into(), self.render_systems(new, cx)),
            View::Adding => self.render_adding(cx),
        }
    }

    fn view_button(
        &self,
        id: &'static str,
        words: &'static str,
        view: impl Fn() -> View + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ui::button(id, words, Weight::Plain, cx)
            .on_click(cx.listener(move |shell, _, window, cx| shell.show_view(view(), window, cx)))
            .into_any_element()
    }

    pub fn render_name_field(
        &self,
        label: &'static str,
        ready: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(setup) = &self.setup else {
            return div().into_any_element();
        };
        let input = Input::new(&setup.field).aria_label(label);
        let line = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(names::field(label, input)))
            .child(self.next_button("Set up", ready, cx));
        let about = "What you'd type after ssh. meh asks for a password if it needs one. A link from another gateway works too.";
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(ui::label(label, cx))
            .child(line)
            .child(ui::quiet(about, cx).line_height(relative(1.45)))
            .into_any_element()
    }

    fn render_start(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let hub = self.hub.read(cx);
        let mut content = vec![];
        if hub.is_shut_in() {
            let title = format!("Another computer can't reach {}", hub.gateway_name());
            let words = "It's in WSL, which only this PC can connect to. So the other computer becomes your gateway. Your settings can move there, and this PC keeps running threads.";
            content.push(notice(title, words, cx));
        }
        let ready = !setup.field.read(cx).value().trim().is_empty() && !setup.waiting;
        content.push(self.render_name_field(COMPUTER_OR_SERVER, ready, cx));
        content.extend(self.render_here(cx));
        let command = ui::button("command", "No SSH? Use a command", Weight::Quiet, cx)
            .text_color(look(cx).quiet)
            .on_click(
                cx.listener(|shell, _, window, cx| shell.show_view(View::Command, window, cx)),
            );
        content.push(self.foot(Some(command.into_any_element()), vec![], cx));
        content
    }

    fn render_command(&self, new: &NewDevice, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(code) = &new.code else {
            return vec![busy("Getting a code", cx)];
        };
        if code.expires_ms <= meh_client::now_ms() {
            let fresh = ui::button("fresh", "Get a new one", Weight::Plain, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.fresh_code(window, cx)));
            let line = div().flex().items_center().gap(px(10.));
            let line = line.child(text("That command ran out.", cx)).child(fresh);
            return vec![line.into_any_element()];
        }
        let join = |installer: &Installer| installer.join_command(&code.addresses, &code.code);
        let command = self.install_command(join, cx);
        if !self.has_an_installer() {
            return vec![command];
        }
        let waits = div()
            .flex()
            .flex_wrap()
            .justify_between()
            .gap(px(8.))
            .child(busy("Waiting for it to join", cx))
            .child(ui::quiet("Works once, for 10 minutes", cx));
        vec![command, waits.into_any_element()]
    }

    fn render_gateway_command(&self, new: &NewDevice, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let words = "Run this on the other computer. It works on Linux and on a Mac.";
        let is_empty = setup.field.read(cx).value().trim().is_empty();
        let back = self.view_button("by-name", "Back", || View::Start, cx);
        let next = self.next_button("Continue", !is_empty, cx);
        vec![
            text(words, cx).into_any_element(),
            self.install_command(|it| it.gateway_command(&new.own_code), cx),
            field("Then paste the link it prints", &setup.field, cx),
            self.foot(None, vec![back, next], cx),
        ]
    }

    fn render_nothing_yet(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let gateway = self.hub.read(cx).gateway_name();
        let input = Input::new(&setup.field).aria_label("Code it shows");
        let code = div()
            .w(px(104.))
            .child(names::field("Code it shows", input));
        let accept = ui::button("accept", "Let it in", Weight::Plain, cx)
            .when(setup.waiting, |button| button.opacity(0.5))
            .children(names::off(setup.waiting))
            .children(working(setup.waiting, cx))
            .on_click(cx.listener(|shell, _, window, cx| shell.setup_next(window, cx)));
        let command = self.view_button("new-command", "New command", || View::Command, cx);
        let rows = [
            Row::new(format!("It can't reach {gateway}"))
                .detail("Put both on one network. Tailscale does that from anywhere."),
            Row::new("curl can't connect")
                .detail("Put both on one network, and let meh through this computer's firewall."),
            Row::new("The code has expired")
                .detail("Codes work once, for 10 minutes. Run a new command.")
                .control(command),
            Row::new("It belongs to another gateway")
                .detail("Run meh setup reset there, then the command again."),
            Row::new("It shows a code").show(code).control(accept),
        ];
        let back = self.view_button("back-to-command", "Back", || View::Command, cx);
        vec![
            group(rows.map(|row| row.render(cx))),
            self.foot(None, vec![back], cx),
        ]
    }

    fn render_failed(
        &self,
        new: &NewDevice,
        failed: &Failed,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut content = vec![text(failed.why.clone(), cx).into_any_element()];
        if failed.next == Next::Command {
            content.push(
                text(
                    "If you can open a terminal on it some other way, run this there:",
                    cx,
                )
                .into_any_element(),
            );
            content.extend(self.render_command(new, cx));
        }
        let (host, leaves) = (failed.host.clone(), failed.next == Next::Leave);
        let words = match leaves {
            true => "Leave it and join",
            false => "Try again",
        };
        let again = ui::button("again", words, Weight::Main, cx).on_click(cx.listener(
            move |shell, _, window, cx| shell.reach_again(host.clone(), leaves, window, cx),
        ));
        let back = self.view_button("by-name", "Back", || View::Start, cx);
        content.push(self.foot(None, vec![back, again.into_any_element()], cx));
        content
    }

    fn render_systems(&self, new: &NewDevice, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let typed = setup.field.read(cx).value().trim().to_lowercase();
        let find = Input::new(&setup.field).aria_label("Find a system");
        let to_add = self.systems_to_add(cx);
        let there = new.systems.iter().flatten().filter(|system| {
            let is_it = |(what, ..): &(Pick, bool, bool)| *what == Pick::Wsl(system.name.clone());
            !to_add.iter().any(is_it)
        });
        let look = look(cx);
        let line = |id: usize| {
            div()
                .id(("system", id))
                .flex()
                .items_center()
                .gap(px(12.))
                .min_h(px(36.))
                .px(px(14.))
                .bg(look.panel)
        };
        let is_wanted = |name: &str| name.to_lowercase().contains(&typed);
        let mut rows = vec![];
        for system in there.filter(|it| is_wanted(&it.name)) {
            let tick = ui::icon("check").size(px(14.)).text_color(look.quiet);
            rows.push(
                line(rows.len())
                    .child(div().w(px(16.)).child(tick))
                    .child(
                        div()
                            .flex_1()
                            .text_color(look.quiet)
                            .child(system.name.clone()),
                    )
                    .child(ui::quiet("Added", cx)),
            );
        }
        for (what, gateway, is_running) in to_add {
            let name = name_of(&what);
            if !is_wanted(&name) {
                continue;
            }
            let on = new.ticked.contains(&name);
            let state = match (gateway, is_running) {
                (true, _) => "A gateway of its own",
                (_, true) => "Running",
                (_, false) => "Stopped",
            };
            let row = line(rows.len());
            let row = match gateway {
                true => row
                    .child(div().w(px(16.)))
                    .child(div().flex_1().text_color(look.quiet).child(name)),
                false => row
                    .role(Role::CheckBox)
                    .named(name.clone())
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(|style| style.bg(look.raise_2))
                    .child(ui::tick_box(("tick", rows.len()), on, cx))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::MEDIUM)
                            .child(name.clone()),
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| shell.tick(name.clone(), cx))),
            };
            rows.push(row.child(ui::quiet(state, cx)));
        }
        let mut content = vec![names::field("Find a system", find).into_any_element()];
        content.push(match rows.is_empty() {
            true => text("None by that name.", cx).into_any_element(),
            false => div()
                .id("systems")
                .max_h(px(300.))
                .overflow_y_scrollbar()
                .child(group(rows))
                .into_any_element(),
        });
        let words =
            "meh keeps the ones you add running while this app is open, which takes memory.";
        content.push(text(words, cx).into_any_element());
        let ticked = new.ticked.clone();
        let label = match ticked.len() {
            0 => "Add".to_owned(),
            n => format!("Add {n}"),
        };
        let add = ui::button("add-systems", label, Weight::Main, cx)
            .when(ticked.is_empty(), |button| button.opacity(0.5))
            .children(names::off(ticked.is_empty()))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let all = ticked.iter().cloned().map(Pick::Wsl).collect();
                shell.add_from_here(all, window, cx);
            }));
        let back = self.view_button("by-name", "Back", || View::Start, cx);
        content.push(self.foot(None, vec![back, add.into_any_element()], cx));
        content
    }

    fn tick(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(id) = self.setup.as_ref().map(|setup| setup.id) else {
            return;
        };
        if let Some(new) = self.new_device(id)
            && !new.ticked.remove(&name)
        {
            new.ticked.insert(name);
        }
        cx.notify();
    }

    fn render_adding(&self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let is_going = self.is_adding();
        let title = match (&self.adding[..], is_going) {
            ([only], _) => format!("Adding {}", name_of(&only.what)),
            (all, true) => format!("Adding {} systems", all.len()),
            (all, false) => {
                let joined = |it: &&Added| matches!(it.stands, Stands::Joined(_));
                let added = all.iter().filter(joined).count();
                match added == all.len() {
                    true => format!("Added {added} systems"),
                    false => format!("Added {added} of {} systems", all.len()),
                }
            }
        };
        let hub = self.hub.read(cx);
        let rows = self.adding.iter().map(|added| {
            let row = Row::new(name_of(&added.what));
            let row = match &added.stands {
                Stands::Waits => row.state("Waiting", cx),
                Stands::Works => row.show(busy("Setting it up", cx)),
                Stands::Failed(why) => row.detail(why.clone()).refused(true),
                Stands::Joined(id) => {
                    let info = hub.index.workers.get(id);
                    let is_online = info.is_some_and(|info| info.online);
                    row.state(if is_online { "Joined" } else { "Connecting" }, cx)
                }
            };
            row.render(cx)
        });
        let mut content = vec![group(rows.collect::<Vec<_>>())];
        if is_going {
            let words = "You can close this. It carries on while the app is open.";
            content.push(text(words, cx).into_any_element());
        } else if self.is_late() {
            content.push(text(LATE_WORDS, cx).into_any_element());
        }
        let close = ui::button("close-adding", "Close", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.close_setup(window, cx)));
        let mut buttons = div().flex().justify_end().gap(px(8.));
        if !is_going
            && !self
                .adding
                .iter()
                .any(|it| matches!(it.stands, Stands::Joined(_)))
        {
            buttons = buttons.child(self.view_button("by-name", "Back", || View::Start, cx));
        }
        content.push(buttons.child(close).into_any_element());
        (title, content)
    }

    pub fn render_joined(
        &self,
        worker: DeviceId,
        agents: &Agents,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let hub = self.hub.read(cx);
        let name = hub.device_name(worker);
        if let Some(before) = devices::was_here_before(&hub.index, worker)
            && self.setup.as_ref().is_some_and(|setup| !setup.is_a_copy)
        {
            return self.render_again(worker, before, cx);
        }
        let info = hub.index.workers.get(&worker).cloned().unwrap_or_default();
        let lines = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(self.agent_lines(worker, &info, agents, true, cx))
            .into_any_element();
        let mut rows = vec![self.group_row(Grouped::Device(worker), cx)];
        rows.extend(self.clones_row(worker, &info, cx));
        let mut content = vec![lines, rows::group(rows)];
        content.extend(
            info.to_stay_on
                .map(|words| notice(format!("Keep {name} on"), &words, cx)),
        );
        let another = ui::button("another", "Add another", Weight::Quiet, cx)
            .text_color(look(cx).quiet)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_computer(window, cx)));
        let done = self.next_button("Done", true, cx);
        content.push(self.foot(Some(another.into_any_element()), vec![done], cx));
        (format!("{name} joined"), content)
    }

    fn render_again(
        &self,
        worker: DeviceId,
        before: DeviceId,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let hub = self.hub.read(cx);
        let name = hub.device_name(before);
        let its = hub.device_name(worker);
        let replace = ui::button("replace-device", "Replace it", Weight::Main, cx)
            .on_click(cx.listener(move |shell, _, _, cx| shell.take_its_place(worker, before, cx)));
        let keep = ui::button("keep-both", "Keep both", Weight::Plain, cx).on_click(cx.listener(
            |shell, _, _, cx| {
                if let Some(setup) = &mut shell.setup {
                    setup.is_a_copy = true;
                }
                cx.notify();
            },
        ));
        let rows = [
            Row::new(format!("Yes, it's {name}"))
                .detail("It was set up again. It takes the old one's place, with its name, group and tags. Threads that aren't on it any more leave your list.")
                .control(replace),
            Row::new("No, it's a copy")
                .detail(format!("A cloned disk, for example. Both stay, and this one is {its}."))
                .control(keep),
        ];
        let words = format!("It's the same computer as {name}, which is offline.");
        let content = vec![
            text(words, cx).into_any_element(),
            group(rows.map(|row| row.render(cx))),
        ];
        (format!("Is this {name}?"), content)
    }

    fn take_its_place(&mut self, new: DeviceId, before: DeviceId, cx: &mut Context<Self>) {
        let devices = &self.hub.read(cx).index.state.devices;
        let Some(old) = devices.get(&before).cloned() else {
            return;
        };
        self.change(Op::DeviceGone { id: before }, cx);
        let (name, group) = (old.name, old.group);
        self.change(Op::DeviceName { id: new, name }, cx);
        self.change(Op::DeviceGroup { id: new, group }, cx);
        self.change(
            Op::DeviceThreads {
                id: new,
                on: !old.no_threads,
            },
            cx,
        );
        for tag in old.tags {
            self.change(
                Op::DeviceTag {
                    id: new,
                    tag,
                    on: true,
                },
                cx,
            );
        }
        for harness in old.mehs_copies {
            let mehs_copy = true;
            self.change(
                Op::DeviceAgent {
                    id: new,
                    harness,
                    mehs_copy,
                },
                cx,
            );
        }
    }

    pub fn show_joined(&mut self, device: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let mut new = NewDevice::new(BTreeSet::new(), View::Start);
        new.joined = Some(device);
        let step = Step::Computer(Box::new(new));
        self.setup = Some(Setup::new(step, "", window, cx));
        self.setup_shown(window, cx);
        self.wait_for(Some(device), cx);
    }

    pub fn leave_joined(&mut self, worker: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_setup(window, cx);
        if self.at.page().is_some() {
            return self.go(At::Device(worker), window, cx);
        }
        if matches!(self.at, At::New(_)) {
            self.composer.start.on = Some(Where::Computer { id: worker });
            self.ask_for_models(window, cx);
        }
        let name = self.hub.read(cx).device_name(worker);
        self.toast(format!("{name} added"), None, cx);
    }
}

pub const LATE_WORDS: &str =
    "It joined, but it hasn't connected yet. To see why, run this there: meh status";

pub fn notice(title: impl Into<SharedString>, words: &str, cx: &App) -> AnyElement {
    let look = look(cx);
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .px(px(14.))
        .py(px(11.))
        .rounded(px(8.))
        .bg(look.raise_2)
        .child(div().font_weight(FontWeight::MEDIUM).child(title.into()))
        .child(text(words.to_owned(), cx))
        .into_any_element()
}

pub fn steps(all: Vec<(String, bool)>, now: Option<&'static str>, cx: &App) -> AnyElement {
    let past = all.into_iter().map(|(words, is_fine)| match is_fine {
        true => done(words, cx),
        false => failed(words, cx),
    });
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .children(past)
        .children(now.map(|now| busy(now, cx)))
        .into_any_element()
}
