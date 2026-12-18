use crate::{
    setup::{Pick, Setup, Step, first_run::own_name},
    shell::Shell,
    ui::{busy, sentence, text, trouble_line},
};
use gpui_kit::*;
use meh_desktop::{
    setup,
    standing::{ItsGateway, Standing},
};
use meh_link::{api::ErrorCode, client::ClientError, keys::DeviceKey, pairing::Code};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, time::Duration};
use tokio::task::JoinSet;

pub const ANOTHER_WAY_IN: &str = "Or reach it with SSH, or paste a link from meh setup code";
const LOOKS_AGAIN: Duration = Duration::from_secs(5);

pub struct LetIn {
    gateway: ItsGateway,
    trouble: Option<String>,
    _asking: Task<()>,
}

impl Setup {
    fn is_someones_first(&self) -> bool {
        self.is_first_run() && self.leaving.is_none()
    }

    pub fn standing_of(&self, place: &Pick) -> Option<&Standing> {
        match place {
            Pick::Here => self.here.as_ref(),
            Pick::Wsl(name) => {
                let mut systems = self.systems.iter().flatten();
                systems.find(|it| it.name == *name)?.standing.as_ref()
            }
        }
    }

    pub fn belongs_to(&self, place: &Pick) -> Option<&ItsGateway> {
        let standing = self.standing_of(place).filter(|_| self.is_someones_first());
        standing.and_then(Standing::its_gateway)
    }

    pub fn gateways_known_here(&self) -> Vec<(Pick, ItsGateway)> {
        let systems = self.systems.iter().flatten();
        let places = systems.map(|it| Pick::Wsl(it.name.clone()));
        let places = std::iter::once(Pick::Here).chain(places);
        let mut seen = BTreeSet::new();
        places
            .filter_map(|place| Some((place.clone(), self.belongs_to(&place)?.clone())))
            .filter(|(_, gateway)| seen.insert(gateway.id))
            .collect()
    }

    fn only_gateway_here(&self) -> Option<Pick> {
        let systems = self.systems.iter().flatten();
        let places = systems.map(|it| Pick::Wsl(it.name.clone()));
        let mut all = std::iter::once(Pick::Here)
            .chain(places)
            .filter(|place| self.standing_of(place) == Some(&Standing::Gateway));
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
    pub fn use_the_gateway_here(&mut self, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        let is_undecided = matches!(setup.step, Step::Choose)
            && setup.is_someones_first()
            && !setup.waiting
            && setup.picked.is_none();
        let Some(place) = setup.only_gateway_here().filter(|_| is_undecided) else {
            return;
        };
        setup.shares = None;
        self.run_agents_on(place, cx);
    }

    pub fn ask_to_be_let_in(
        &mut self,
        gateway: ItsGateway,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_agents_elsewhere(window, cx);
        if let Some(setup) = &self.setup {
            setup.start_typing("you@192.168.1.24", window, cx);
        }
        let asking = self.keep_asking(gateway.addresses.clone(), cx);
        if let Some(Setup {
            step: Step::Another { let_in, .. },
            ..
        }) = &mut self.setup
        {
            *let_in = Some(LetIn {
                gateway,
                trouble: None,
                _asking: asking,
            });
        }
        cx.notify();
    }

    fn keep_asking(&self, addresses: Vec<String>, cx: &mut Context<Self>) -> Task<()> {
        let runtime = self.hub.read(cx).runtime();
        let id = self.setup.as_ref().map(|setup| setup.id);
        cx.spawn(async move |shell, cx| {
            loop {
                let Ok(Some(code)) = shell.update(cx, |shell, _| shell.code_shown(id)) else {
                    return;
                };
                let (device, key) = (
                    DeviceId::made_at(meh_client::now_ms()),
                    DeviceKey::generate(),
                );
                let mut asking = JoinSet::new();
                let asked = setup::pair_once_let_in(addresses.clone(), code, device, key.clone());
                asking.spawn_on(asked, &runtime);
                let Some(Ok(answer)) = asking.join_next().await else {
                    return;
                };
                let trouble = match answer {
                    Ok(paired) => {
                        let _ = shell.update(cx, |shell, cx| {
                            match shell.setup.as_mut().filter(|it| Some(it.id) == id) {
                                Some(setup) if !setup.stage.is_let_in() => {
                                    (setup.waiting, setup.reaching) = (true, None);
                                    shell.switch_to(paired, key, None, cx);
                                }
                                _ => shell.forget_there(paired, key, cx),
                            }
                        });
                        return;
                    }
                    Err(ClientError::Refused {
                        code: ErrorCode::WrongCode | ErrorCode::CodeOver,
                        ..
                    }) => None,
                    Err(error) => Some(error.to_string()),
                };
                let is_new = trouble.is_none();
                let _ = shell.update(cx, |shell, cx| {
                    shell.still_asks(id, trouble, is_new);
                    cx.notify();
                });
                cx.background_executor().timer(LOOKS_AGAIN).await;
            }
        })
    }

    fn code_shown(&self, id: Option<u64>) -> Option<Code> {
        let setup = self.setup.as_ref().filter(|it| Some(it.id) == id)?;
        match &setup.step {
            Step::Another { code, .. } if !setup.stage.is_let_in() => Some(code.clone()),
            _ => None,
        }
    }

    fn still_asks(&mut self, id: Option<u64>, trouble: Option<String>, needs_a_code: bool) {
        let setup = self.setup.as_mut().filter(|it| Some(it.id) == id);
        if let Some(Setup {
            step:
                Step::Another {
                    code,
                    let_in: Some(let_in),
                    ..
                },
            ..
        }) = setup
        {
            let_in.trouble = trouble;
            if needs_a_code {
                *code = Code::generate();
            }
        }
    }

    pub fn render_let_in(
        &self,
        let_in: &LetIn,
        code: &Code,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let name = &let_in.gateway.name;
        let words = "Open meh where you already use it. Go to Settings, Devices, Add device, and type this code there:";
        let state = match &let_in.trouble {
            Some(trouble) => trouble_line(&sentence(trouble), cx),
            None => busy(format!("Waiting for {name} to let this app in"), cx),
        };
        vec![
            text(words, cx).into_any_element(),
            self.command_box(code.reveal().to_owned(), cx),
            state,
        ]
    }
}

impl LetIn {
    pub fn title(&self) -> String {
        format!("Connect to {}", self.gateway.name)
    }
}
