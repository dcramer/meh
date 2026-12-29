use crate::{
    setup::{Pick, Setup, Step, first_run::own_name},
    shell::Shell,
    theme::{MONO, look},
    ui::{self, Hangs as _, Weight, busy, heading, sentence, text, trouble_line},
};
use gpui_kit::*;
use meh_desktop::{
    device_role::{DeviceRole, GatewayTarget},
    setup,
};
use meh_link::{api::ErrorCode, client::ClientError, keys::DeviceKey, pairing::Code};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, time::Duration};
use tokio::{sync::watch, task::JoinSet};

const LOOKS_AGAIN: Duration = Duration::from_secs(5);

pub struct LetIn {
    gateway: GatewayTarget,
    is_ours: bool,
    code: Code,
    is_heard: Option<bool>,
    trouble: Option<ClientError>,
    _asking: Task<()>,
}

impl Setup {
    pub fn is_someones_first(&self) -> bool {
        self.is_first_run() && self.leaving.is_none()
    }

    pub fn standing_of(&self, place: &Pick) -> Option<&DeviceRole> {
        match place {
            Pick::Here => self.here.as_ref(),
            Pick::Wsl(name) => {
                let mut systems = self.systems.iter().flatten();
                systems.find(|it| it.name == *name)?.standing.as_ref()
            }
        }
    }

    pub fn belongs_to(&self, place: &Pick) -> Option<&GatewayTarget> {
        let standing = self.standing_of(place).filter(|_| self.is_someones_first());
        standing.and_then(DeviceRole::its_gateway)
    }

    pub fn gateways_known_here(&self) -> Vec<GatewayTarget> {
        let systems = self.systems.iter().flatten();
        let places = systems.map(|it| Pick::Wsl(it.name.clone()));
        let places = std::iter::once(Pick::Here).chain(places);
        let mut seen = BTreeSet::new();
        places
            .filter_map(|place| self.belongs_to(&place).cloned())
            .filter(|gateway| seen.insert(gateway.id))
            .collect()
    }

    pub fn only_gateway_here(&self) -> Option<Pick> {
        let systems = self.systems.iter().flatten();
        let places = systems.map(|it| Pick::Wsl(it.name.clone()));
        let mut all = std::iter::once(Pick::Here)
            .chain(places)
            .filter(|place| self.standing_of(place) == Some(&DeviceRole::Gateway));
        all.next().filter(|_| all.next().is_none())
    }
}

pub fn place_name(place: &Pick) -> String {
    match place {
        Pick::Here => format!("This {}", own_name()),
        Pick::Wsl(system) => format!("{system}, in WSL"),
    }
}

impl Shell {
    pub fn ask_to_be_let_in(&mut self, gateway: GatewayTarget, cx: &mut Context<Self>) {
        let is_free = |setup: &&Setup| !setup.waiting && !setup.stage.is_let_in();
        let Some(setup) = self.setup.as_ref().filter(is_free) else {
            return;
        };
        let known = setup.gateways_known_here();
        let is_ours = known.iter().any(|it| it.id == gateway.id);
        let asking = self.keep_asking(gateway.addresses.clone(), cx);
        if let Some(setup) = &mut self.setup {
            (setup.trouble, setup.picked) = (None, None);
            setup.step = Step::LetIn(Box::new(LetIn {
                gateway,
                is_ours,
                code: Code::generate(),
                is_heard: None,
                trouble: None,
                _asking: asking,
            }));
        }
        self.keep_diagnostics_answer(cx);
        cx.notify();
    }

    fn keep_asking(&self, addresses: Vec<String>, cx: &mut Context<Self>) -> Task<()> {
        let runtime = self.hub.read(cx).runtime();
        let id = self.setup.as_ref().map(|setup| setup.id);
        cx.spawn(async move |shell, cx| {
            let device = DeviceId::made_at(meh_client::now_ms());
            let key = DeviceKey::generate();
            loop {
                let Ok(Some(code)) = shell.update(cx, |shell, _| {
                    let asks = shell.asks_to_be_let_in(id)?;
                    Some(asks.code.clone())
                }) else {
                    return;
                };
                let (says, mut is_heard) = watch::channel(None);
                let mut asking = JoinSet::new();
                let asked =
                    setup::ask_to_be_let_in(addresses.clone(), code, device, key.clone(), says);
                asking.spawn_on(asked, &runtime);
                let answer = loop {
                    tokio::select! {
                        answer = asking.join_next() => break answer,
                        Ok(()) = is_heard.changed() => {
                            let now = *is_heard.borrow_and_update();
                            let _ = shell.update(cx, |shell, cx| {
                                if let Some(asks) = shell.asks_to_be_let_in(id) {
                                    (asks.is_heard, asks.trouble) = (now, None);
                                }
                                cx.notify();
                            });
                        }
                    }
                };
                let Some(Ok(answer)) = answer else { return };
                let trouble = match answer {
                    Ok(paired) => {
                        let _ = shell.update(cx, |shell, cx| {
                            if shell.asks_to_be_let_in(id).is_none() {
                                return shell.forget_there(paired, key, cx);
                            }
                            if let Some(setup) = &mut shell.setup {
                                setup.waiting = true;
                            }
                            shell.switch_to(paired, key, None, cx);
                        });
                        return;
                    }
                    Err(ClientError::Refused {
                        code: ErrorCode::WrongCode | ErrorCode::CodeOver,
                        ..
                    }) => None,
                    Err(error) => Some(error),
                };
                let waits = trouble.is_some();
                let _ = shell.update(cx, |shell, cx| {
                    if let Some(asks) = shell.asks_to_be_let_in(id) {
                        if trouble.is_none() {
                            asks.code = Code::generate();
                        }
                        asks.trouble = trouble;
                    }
                    cx.notify();
                });
                if waits {
                    cx.background_executor().timer(LOOKS_AGAIN).await;
                }
            }
        })
    }

    fn asks_to_be_let_in(&mut self, id: Option<u64>) -> Option<&mut LetIn> {
        let setup = self.setup.as_mut().filter(|it| Some(it.id) == id)?;
        match &mut setup.step {
            Step::LetIn(let_in) if !setup.stage.is_let_in() => Some(let_in),
            _ => None,
        }
    }

    pub fn render_let_in(&self, let_in: &LetIn, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let name = &let_in.gateway.name;
        let is_let_in = self
            .setup
            .as_ref()
            .is_some_and(|setup| setup.stage.is_let_in());
        if is_let_in {
            return vec![
                heading(format!("Connecting to {name}")).into_any_element(),
                busy("Almost there", cx),
            ];
        }
        let leave = match let_in.is_ours {
            true => ui::button("start-fresh", "Start fresh", Weight::Quiet, cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.start_fresh(cx))),
            false => ui::button("start-over", "Back", Weight::Plain, cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.back_to_the_start(cx))),
        };
        let refused = self.setup.as_ref().and_then(|it| it.trouble.clone());
        let failed = match &let_in.trouble {
            Some(ClientError::Unreachable { .. } | ClientError::Lost) => {
                Some((format!("Can't reach {name}"), None))
            }
            Some(trouble) => Some((
                format!("Can't reach {name}"),
                Some(sentence(&trouble.to_string())),
            )),
            None => refused.map(|why| (format!("Can't connect to {name}"), Some(sentence(&why)))),
        };
        if let Some((title, why)) = failed {
            let gateway = let_in.gateway.clone();
            let again = ui::button("again", "Try again", Weight::Main, cx).on_click(
                cx.listener(move |shell, _, _, cx| shell.ask_to_be_let_in(gateway.clone(), cx)),
            );
            let why = why.map(|why| trouble_line(&why, cx));
            let buttons = div().flex().items_center().gap(px(8.));
            let mut content = vec![heading(title).into_any_element()];
            content.extend(why);
            content.push(buttons.child(again).child(leave).into_any_element());
            return content;
        }
        let code = div()
            .id("code")
            .aria_label(let_in.code.reveal().to_owned())
            .font_family(MONO)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(44.))
            .line_height(relative(1.2))
            .text_color(look(cx).text)
            .child(let_in.code.reveal().to_owned());
        let elsewhere = (let_in.is_heard == Some(false)).then(|| {
            text("There, choose Settings, Devices, Add device, Computer.", cx).into_any_element()
        });
        let stuck = ui::button("stuck", "Can't get to it?", Weight::Quiet, cx)
            .hangs_right()
            .text_color(look(cx).quiet)
            .on_click(cx.listener(|shell, _, window, cx| shell.reach_ones_own(window, cx)));
        let foot = div()
            .flex()
            .items_center()
            .child(leave)
            .child(div().flex_1())
            .child(stuck);
        let mut content = vec![
            heading("Type this on your other computer").into_any_element(),
            code.into_any_element(),
            busy(format!("Waiting for {name}"), cx),
        ];
        content.extend(elsewhere);
        content.push(foot.into_any_element());
        content
    }
}
