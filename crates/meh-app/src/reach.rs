use crate::{
    look::look,
    names,
    setup::{Setup, Step, Way, busy, field, text, trouble_line},
    shell::Shell,
    ui::{self, Weight, mono},
};
use gpui_kit::{
    component::input::{Input, InputState},
    *,
};
use meh_client::{
    setup,
    ssh::{self, Doing, Goal, Kind, News, Question, Reached, SshError},
};
use meh_link::{client, pairing::Code};
use std::time::Duration;

pub struct Reaching {
    host: String,
    words: &'static str,
    asks: Option<Question>,
    last_asked: Option<String>,
    was_wrong: bool,
    answer: Entity<InputState>,
    has_asked: bool,
    _task: Task<()>,
}

pub struct SwitchTo {
    name: String,
    addresses: Vec<String>,
    code: Option<Code>,
}

const TUNNEL_OPENS: Duration = Duration::from_secs(3);

impl Shell {
    pub fn add_typed(&mut self, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        if setup::is_a_command(&typed) {
            let words =
                "That's a command. Run it on the other device, or type that device's name here.";
            return self.setup_failed(words.into(), cx);
        }
        if setup::is_an_address(&typed) {
            let Some((addresses, code)) = client::read_invitation(&typed) else {
                return self.setup_failed("That isn't a device or a link.".into(), cx);
            };
            let name = addresses[0].trim_end_matches(":7433").to_owned();
            return self.ask_to_switch(name, addresses, code, cx);
        }
        if !ssh::is_host(&typed) {
            return self.setup_failed("That isn't a device or a link.".into(), cx);
        }
        self.reach(typed, window, cx);
    }

    fn own_addresses(&self, cx: &App) -> Vec<String> {
        let hub = self.hub.read(cx);
        let gateway = hub.link.as_ref().map(|link| link.paired().gateway);
        let device = gateway.and_then(|gateway| hub.index.state.devices.get(&gateway));
        let its = device.and_then(|device| device.gateway.as_ref());
        its.map_or_else(Vec::new, |its| its.addresses.clone())
    }

    fn ask_to_switch(
        &mut self,
        name: String,
        addresses: Vec<String>,
        code: Option<Code>,
        cx: &mut Context<Self>,
    ) {
        let own = self.own_addresses(cx);
        let gateway = self.hub.read(cx).gateway_name();
        let is_shared = |address: &String| address.starts_with("127.");
        if addresses
            .iter()
            .any(|it| own.contains(it) && !is_shared(it))
        {
            let words = format!("That's {gateway}, the gateway this app uses.");
            return self.setup_failed(words, cx);
        }
        if let Some(setup) = &mut self.setup {
            setup.waiting = false;
            setup.switch_to = Some(SwitchTo {
                name,
                addresses,
                code,
            });
        }
        cx.notify();
    }

    fn switch_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.setup.as_mut().and_then(|setup| setup.switch_to.take());
        let Some(SwitchTo {
            addresses, code, ..
        }) = to
        else {
            return;
        };
        let mut setup = Setup::another_gateway(&self.hub, window, cx);
        setup.step = Step::another();
        setup.start_typing("atlas", window, cx);
        let link = match &code {
            Some(code) => client::invitation(&addresses, code.reveal()),
            None => addresses[0].clone(),
        };
        setup
            .field
            .update(cx, |field, cx| field.set_value(link, window, cx));
        self.setup = Some(setup);
        self.setup_shown(window, cx);
        if let Some(code) = code {
            self.pair_in(None, addresses, code, cx);
        }
    }

    pub fn reach(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        setup.waiting = true;
        if matches!(setup.step, Step::Another { .. }) {
            let goal = Goal::Gateway {
                code: Code::generate(),
                leaves: setup.leaving.is_some(),
            };
            return self.reach_for(host, goal, window, cx);
        }
        self.join_at(host, None, window, cx);
    }

    fn join_at(
        &mut self,
        host: String,
        address: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            return self.setup_failed("This app isn't connected to your gateway.".into(), cx);
        };
        self.ask_either(
            link.new_code(),
            window,
            cx,
            |shell, new, window, cx| match new {
                Ok(new) => {
                    let goal = Goal::Join {
                        addresses: address.map_or(new.addresses, |address| vec![address]),
                        code: new.code,
                    };
                    shell.reach_for(host, goal, window, cx);
                }
                Err(error) => shell.setup_failed(error, cx),
            },
        );
    }

    fn reach_for(&mut self, host: String, goal: Goal, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let carried = hub.updates.carried.clone();
        let mut following = ssh::set_up(&hub.runtime(), host.clone(), goal, carried);
        let task = cx.spawn_in(window, async move |shell, cx| {
            while let Some(news) = following.news.recv().await {
                let told =
                    shell.update_in(cx, |shell, window, cx| shell.ssh_told(news, window, cx));
                if told.is_err() {
                    return;
                }
            }
        });
        let Some(setup) = &mut self.setup else { return };
        setup.waiting = true;
        setup.reaching = Some(Reaching {
            host,
            words: "Connecting",
            asks: None,
            last_asked: None,
            was_wrong: false,
            answer: setup.second.clone(),
            has_asked: false,
            _task: task,
        });
        cx.notify();
    }

    fn reaching(&mut self) -> Option<&mut Reaching> {
        self.setup.as_mut()?.reaching.as_mut()
    }

    fn ssh_told(&mut self, news: News, window: &mut Window, cx: &mut Context<Self>) {
        match news {
            News::Doing(doing) => {
                if let Some(reaching) = self.reaching() {
                    reaching.words = match doing {
                        Doing::Connecting => "Connecting",
                        Doing::Sending => "Putting meh on it",
                        Doing::SettingUp => "Setting it up",
                    };
                }
            }
            News::Asks(question) => self.ssh_asks(question, window, cx),
            News::Answered => {
                if let Some(reaching) = self.reaching() {
                    reaching.asks = None;
                }
            }
            News::Done(done) => self.ssh_done(done, cx),
        }
        cx.notify();
    }

    fn ssh_asks(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.new(|cx| InputState::new(window, cx).masked(true));
        cx.subscribe_in(&answer, window, |shell, _, event, _, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = event {
                shell.answer_ssh_typed(cx);
            }
        })
        .detach();
        if question.kind == Kind::Secret {
            answer.update(cx, |field, cx| field.focus(window, cx));
        }
        if let Some(reaching) = self.reaching() {
            reaching.was_wrong = reaching.last_asked.as_ref() == Some(&question.words);
            reaching.last_asked = Some(question.words.clone());
            reaching.has_asked |= matches!(question.kind, Kind::Secret | Kind::Notice);
            reaching.answer = answer;
            reaching.asks = Some(question);
        }
    }

    fn answer_ssh_typed(&mut self, cx: &mut Context<Self>) {
        let typed = self.reaching().map(|reaching| reaching.answer.clone());
        if let Some(typed) = typed {
            let typed = typed.read(cx).value().to_string();
            self.answer_ssh(typed, cx);
        }
    }

    fn answer_ssh(&mut self, answer: String, cx: &mut Context<Self>) {
        if let Some(question) = self.reaching().and_then(|reaching| reaching.asks.take()) {
            let _ = question.answer.send(Some(answer));
        }
        cx.notify();
    }

    fn ssh_done(&mut self, done: Result<Reached, SshError>, cx: &mut Context<Self>) {
        let is_first = matches!(
            self.setup,
            Some(Setup {
                step: Step::Another { .. },
                ..
            })
        );
        match done {
            Ok(Reached::Joined) => {
                if let Some(reaching) = self.reaching() {
                    reaching.words = "Waiting for it to connect";
                }
            }
            Ok(Reached::Gateway { addresses, code }) => {
                let Some(reaching) = self.setup.as_mut().and_then(|it| it.reaching.take()) else {
                    return;
                };
                match code {
                    Some(code) if is_first => self.pair_in(None, addresses, code, cx),
                    code => self.ask_to_switch(reaching.host, addresses, code, cx),
                }
            }
            Err(error) => {
                let Some(setup) = &mut self.setup else { return };
                if matches!(setup.step, Step::Joined { .. }) {
                    return;
                }
                let Some(reaching) = setup.reaching.take() else {
                    return;
                };
                let host = reaching.host;
                let can_carry = error == SshError::CantReach && !reaching.has_asked;
                let words = match &error {
                    SshError::CantReach => {
                        let gateway = self.hub.read(cx).gateway_name();
                        let or = match can_carry {
                            true => {
                                " Or connect through this app, which only works while it's open."
                            }
                            false => "",
                        };
                        format!(
                            "can't reach {gateway} from {host}. Put both on the same network, or on a VPN like Tailscale.{or}"
                        )
                    }
                    error => format!("Couldn't set up {host}: {error}."),
                };
                if can_carry {
                    setup.cant_reach = Some(host);
                }
                self.setup_failed(words, cx);
            }
        }
    }

    pub fn carry_through(&mut self, host: &str, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| {
                if !prefs.tunnels.iter().any(|known| known == host) {
                    prefs.tunnels.push(host.to_owned());
                }
            });
            hub.keep_tunnels();
        });
    }

    fn join_through_this_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        let Some(host) = setup.cant_reach.take() else {
            return;
        };
        (setup.trouble, setup.waiting) = (None, true);
        self.carry_through(&host, cx);
        cx.spawn_in(window, async move |shell, cx| {
            cx.background_executor().timer(TUNNEL_OPENS).await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                let still = shell.setup.as_ref().is_some_and(|setup| setup.waiting);
                if still {
                    shell.join_at(host, Some("127.0.0.1".into()), window, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn stop_reaching(&mut self, cx: &mut Context<Self>) {
        if let Some(setup) = &mut self.setup
            && setup.reaching.take().is_some()
        {
            setup.waiting = false;
        }
        cx.notify();
    }

    pub fn add_by(&mut self, to: Way, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        (setup.trouble, setup.cant_reach, setup.switch_to) = (None, None, None);
        if let Step::Computer { way, .. } = &mut setup.step {
            *way = to;
        }
        match to {
            Way::Name => setup.start_typing("atlas", window, cx),
            Way::Command | Way::App => {
                setup.start_typing("ABC234", window, cx);
                self.fresh_code(window, cx);
            }
        }
        cx.notify();
    }

    pub fn render_reaching(&self, cx: &mut Context<Self>) -> Option<(AnyElement, Vec<AnyElement>)> {
        let reaching = self.setup.as_ref()?.reaching.as_ref()?;
        let host = reaching.host.clone();
        let Some(question) = &reaching.asks else {
            let line = div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(ui::label(host, cx))
                .child(busy(reaching.words, cx));
            return Some((line.into_any_element(), vec![]));
        };
        let answers = |id: &'static str, words: &'static str, answer: &'static str, weight| {
            ui::button(id, words, weight, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.answer_ssh(answer.into(), cx)))
                .into_any_element()
        };
        let column = div().flex().flex_col().gap(px(8.));
        let asks = match &question.kind {
            Kind::Secret => {
                let trouble = reaching
                    .was_wrong
                    .then(|| trouble_line("That wasn't right. Try again.", cx));
                let input = Input::new(&reaching.answer).aria_label(question.words.clone());
                let more = ui::button("answer", "Continue", Weight::Main, cx)
                    .on_click(cx.listener(|shell, _, _, cx| shell.answer_ssh_typed(cx)));
                let column = column
                    .child(ui::label(question.words.clone(), cx))
                    .child(names::field("Password", input))
                    .children(trouble)
                    .child(ui::quiet("ssh asks for this. meh doesn't keep it.", cx));
                (column, vec![more.into_any_element()])
            }
            Kind::Trust { key } => {
                let words = format!("ssh hasn't seen {host} before. This is its key:");
                let look = look(cx);
                let column = column
                    .child(text(words, cx))
                    .child(mono(key.clone()).p(px(10.)).rounded(px(8.)).bg(look.raise));
                let buttons = vec![answers("trust", "Connect", "yes", Weight::Main)];
                (column, buttons)
            }
            Kind::YesOrNo => {
                let buttons = vec![
                    answers("no", "No", "no", Weight::Plain),
                    answers("yes", "Yes", "yes", Weight::Main),
                ];
                (column.child(text(question.words.clone(), cx)), buttons)
            }
            Kind::Notice => (column.child(text(question.words.clone(), cx)), vec![]),
        };
        Some((asks.0.into_any_element(), asks.1))
    }

    pub fn render_add_by_name(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        if let Some((reaching, buttons)) = self.render_reaching(cx) {
            return vec![reaching, self.foot(None, buttons, cx)];
        }
        if let Some(to) = &setup.switch_to {
            let gateway = self.hub.read(cx).gateway_name();
            let words = format!(
                "{} is a gateway of its own. This app can use it instead of {gateway}. Settings, keys and threads stay where they are.",
                to.name
            );
            let switch = ui::button("switch", format!("Use {}", to.name), Weight::Main, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.switch_gateway(window, cx)));
            let foot = self.foot(None, vec![switch.into_any_element()], cx);
            return vec![text(words, cx).into_any_element(), foot];
        }
        let is_empty = setup.field.read(cx).value().trim().is_empty();
        let mut content: Vec<_> = vec![field(NAME_OR_LINK, &setup.field, cx)];
        content.extend(self.group_of_new(cx));
        let ways = [
            ("command", "Use a command", Way::Command),
            ("just-app", "Just the app", Way::App),
        ]
        .map(|(id, words, way)| {
            ui::button(id, words, Weight::Quiet, cx)
                .text_color(look(cx).quiet)
                .on_click(cx.listener(move |shell, _, window, cx| shell.add_by(way, window, cx)))
        });
        let ways = div().flex().gap(px(10.)).children(ways).into_any_element();
        let mut buttons = vec![];
        let goes_through = setup.cant_reach.is_some();
        if goes_through {
            let through = ui::button("through", "Connect through this app", Weight::Plain, cx);
            let through = through.on_click(
                cx.listener(|shell, _, window, cx| shell.join_through_this_app(window, cx)),
            );
            buttons.push(through.into_any_element());
        }
        buttons.push(self.next_button("Add", !is_empty, cx));
        content.push(self.foot((!goes_through).then_some(ways), buttons, cx));
        content
    }
}

pub const NAME_OR_LINK: &str = "A device you reach with SSH, or a link from meh";
