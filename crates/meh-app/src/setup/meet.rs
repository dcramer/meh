use crate::{
    look::look,
    setup::{
        Moved, Pick, Setup, Step, Whose,
        first_run::{answer, chevron, group, own_name},
        like_ssh::Place,
        standing_here,
    },
    shell::Shell,
    ui::{self, Hangs as _, Weight, busy, heading},
};
use gpui_kit::*;
use meh_client::link::Following;
use meh_desktop::{
    nearby::{self, Found, Nearby},
    standing::ItsGateway,
    wsl,
};
use std::time::Duration;

const FIRST_LOOK: Duration = Duration::from_millis(1200);
const LONGEST_LOOK: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asks {
    Nothing,
    IfItsThis,
    IfThereIsOne,
}

pub struct Looking {
    nearby: Nearby,
    asks: Asks,
    has_looked: bool,
    _task: Task<()>,
}

impl Looking {
    fn settle(&mut self, is_over: bool) {
        self.has_looked = true;
        if self.asks == Asks::Nothing {
            self.asks = match self.nearby.all() {
                [] if is_over => Asks::IfThereIsOne,
                [] => Asks::Nothing,
                _ => Asks::IfItsThis,
            };
        }
    }

    fn has(&mut self, found: Found) {
        self.nearby.has(found);
        if self.has_looked {
            self.settle(false);
        }
    }
}

impl Setup {
    pub fn found_none_at_first(&self) -> bool {
        let looking = self.looking.as_ref();
        looking.is_some_and(|looking| looking.asks == Asks::IfThereIsOne)
    }

    pub fn gateways_nearby(&self) -> Vec<ItsGateway> {
        let mut all = self.gateways_known_here();
        let found = self.looking.iter().flat_map(|it| it.nearby.all());
        for its in found {
            if !all.iter().any(|known| known.id == its.id) {
                all.push(its.clone());
            }
        }
        all
    }
}

impl Shell {
    pub fn meet(&mut self, cx: &mut Context<Self>) {
        let is_undecided = |setup: &&Setup| {
            matches!(setup.step, Step::Meet) && setup.is_someones_first() && !setup.waiting
        };
        let Some(setup) = self.setup.as_ref().filter(is_undecided) else {
            return;
        };
        if setup.systems.is_none() {
            return;
        }
        if let Some(place) = setup.only_gateway_here() {
            if let Some(setup) = &mut self.setup {
                (setup.step, setup.shares) = (Step::Choose, None);
            }
            return self.run_agents_on(place, cx);
        }
        if let [only] = &setup.gateways_known_here()[..] {
            return self.ask_to_be_let_in(only.clone(), cx);
        }
        if setup.looking.is_none() {
            let looking = self.look_around(cx);
            if let Some(setup) = &mut self.setup {
                setup.looking = Some(looking);
            }
        }
        cx.notify();
    }

    fn look_around(&self, cx: &mut Context<Self>) -> Looking {
        let id = self.setup.as_ref().map(|setup| setup.id);
        let runtime = self.hub.read(cx).runtime();
        let mut following = Following::start(&runtime, nearby::look);
        let task = cx.spawn(async move |shell, cx| {
            let hears = async {
                while let Some(found) = following.news.recv().await {
                    let mut cx = cx.clone();
                    let _ = shell.update(&mut cx, |shell, cx| {
                        shell.looks_around(id, |looking| looking.has(found), cx)
                    });
                }
            };
            let settles = async {
                for (wait, is_over) in [(FIRST_LOOK, false), (LONGEST_LOOK - FIRST_LOOK, true)] {
                    cx.background_executor().timer(wait).await;
                    let mut cx = cx.clone();
                    let _ = shell.update(&mut cx, |shell, cx| {
                        shell.looks_around(id, |looking| looking.settle(is_over), cx)
                    });
                }
            };
            tokio::join!(hears, settles);
        });
        Looking {
            nearby: Nearby::default(),
            asks: Asks::Nothing,
            has_looked: false,
            _task: task,
        }
    }

    fn looks_around(
        &mut self,
        id: Option<u64>,
        change: impl FnOnce(&mut Looking),
        cx: &mut Context<Self>,
    ) {
        let setup = self.setup.as_mut().filter(|it| Some(it.id) == id);
        if let Some(looking) = setup.and_then(|setup| setup.looking.as_mut()) {
            change(looking);
            cx.notify();
        }
    }

    pub fn start_fresh(&mut self, cx: &mut Context<Self>) {
        if let Some(setup) = self.setup.as_mut().filter(|it| !it.stage.is_let_in()) {
            (setup.trouble, setup.picked, setup.waiting) = (None, None, false);
            setup.step = Step::Choose;
        }
        cx.notify();
    }

    fn set_up_this_one(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_fresh(cx);
        let systems = self.setup.as_ref().and_then(|setup| setup.systems.as_ref());
        let only = match systems.map(Vec::as_slice) {
            _ if !wsl::is_here() => Some(Pick::Here),
            Some([only]) => Some(Pick::Wsl(only.name.clone())),
            _ => None,
        };
        if let Some(only) = only {
            self.set_up_first(Place::On(only), window, cx);
        }
    }

    pub fn reach_ones_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reach_another(Whose::Own, window, cx);
    }

    fn connect_to_ones_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nearby = self.setup.as_ref().map(Setup::gateways_nearby);
        match &nearby.unwrap_or_default()[..] {
            [] => self.reach_ones_own(window, cx),
            [only] => self.ask_to_be_let_in(only.clone(), cx),
            _ => {
                if let Some(looking) = self.setup.as_mut().and_then(|it| it.looking.as_mut()) {
                    looking.asks = Asks::IfItsThis;
                }
                cx.notify();
            }
        }
    }

    pub fn nearby_rows(&self, nearby: Vec<ItsGateway>, cx: &mut Context<Self>) -> AnyElement {
        let rows = nearby.into_iter().enumerate().map(|(at, gateway)| {
            let title = format!("Connect to {}", gateway.name);
            answer(("nearby", at), title, "", false, cx)
                .child(chevron(cx))
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.ask_to_be_let_in(gateway.clone(), cx)),
                )
        });
        group(rows.collect()).into_any_element()
    }

    pub fn render_meet(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let nearby = setup.gateways_nearby();
        let asks = match &setup.looking {
            Some(looking) => looking.asks,
            None => Asks::Nothing,
        };
        let fresh = ui::button("start-fresh", "Start fresh", Weight::Quiet, cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.start_fresh(cx)));
        let mut content = match (asks, &nearby[..]) {
            (Asks::Nothing, _) => {
                return vec![
                    heading("Looking for your meh").into_any_element(),
                    busy("On your network", cx),
                ];
            }
            (Asks::IfItsThis, [only]) => {
                let gateway = only.clone();
                let connect = ui::button("connect", "Connect", Weight::Main, cx).on_click(
                    cx.listener(move |shell, _, _, cx| shell.ask_to_be_let_in(gateway.clone(), cx)),
                );
                let buttons = div().flex().items_center().gap(px(8.));
                vec![
                    heading(format!("Connect to {}?", only.name)).into_any_element(),
                    buttons.child(connect).child(fresh).into_any_element(),
                ]
            }
            (Asks::IfItsThis, _) => vec![
                heading("Already use one of these?").into_any_element(),
                self.nearby_rows(nearby, cx),
                div().flex().child(fresh.hangs_left()).into_any_element(),
            ],
            (Asks::IfThereIsOne, _) => {
                let yes = match &nearby[..] {
                    [only] => format!("Yes, connect to {}", only.name),
                    _ => "Yes, connect to it".to_owned(),
                };
                let row = |id: &'static str, title: String| {
                    answer(id, title, "", false, cx).child(chevron(cx))
                };
                let yes = row("yes", yes).on_click(
                    cx.listener(|shell, _, window, cx| shell.connect_to_ones_own(window, cx)),
                );
                let this = row("this", format!("No, set up this {}", own_name())).on_click(
                    cx.listener(|shell, _, window, cx| shell.set_up_this_one(window, cx)),
                );
                let server = row("server", "No, set up a server".to_owned()).on_click(cx.listener(
                    |shell, _, window, cx| shell.set_up_first(Place::Server, window, cx),
                ));
                vec![
                    heading("Already use meh?").into_any_element(),
                    group(vec![yes, this, server]).into_any_element(),
                ]
            }
        };
        content.extend(self.render_shares(setup, cx));
        content
    }

    pub fn may_run_here_too(&self) -> Option<Pick> {
        let setup = self.setup.as_ref()?;
        let is_new = setup.is_someones_first() && !matches!(setup.step, Step::TooHere { .. });
        let is_set_up_here = setup.picked.is_some() || setup.only_gateway_here().is_some();
        if !is_new || is_set_up_here {
            return None;
        }
        if !wsl::is_here() {
            return standing_here().is_none().then_some(Pick::Here);
        }
        let systems = setup.systems.as_ref()?;
        let has_none = systems.iter().all(|it| it.standing.is_none());
        let system = systems.iter().find(|it| it.is_default)?;
        has_none.then(|| Pick::Wsl(system.name.clone()))
    }

    fn answer_too_here(&mut self, is_yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        let Step::TooHere { place, settles } = &setup.step else {
            return;
        };
        let (place, settles) = (place.clone(), *settles);
        let moved = settles.map_or(Moved::Done, Moved::Connected);
        self.setup_moved(moved, window, cx);
        if is_yes {
            self.add_unseen(place, window, cx);
        }
    }

    pub fn render_too_here(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let yes = ui::button("yes", "Yes", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.answer_too_here(true, window, cx)));
        let no = ui::button("just-the-app", "Just the app", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.answer_too_here(false, window, cx)));
        let buttons = div().flex().items_center().gap(px(8.)).child(yes).child(no);
        vec![
            heading(format!("Run agents on this {} too?", own_name()))
                .text_color(look(cx).text)
                .into_any_element(),
            buttons.into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::DeviceId;
    use std::prelude::v1::test;

    fn looking() -> Looking {
        Looking {
            nearby: Nearby::default(),
            asks: Asks::Nothing,
            has_looked: false,
            _task: Task::ready(()),
        }
    }

    fn answers() -> Found {
        Found {
            its: atlas(),
            is_beside: true,
        }
    }

    fn atlas() -> ItsGateway {
        ItsGateway {
            id: DeviceId::made_at(1),
            name: "atlas".into(),
            addresses: vec!["192.168.1.24:7433".into()],
        }
    }

    #[test]
    fn it_looks_first_and_asks_about_what_it_found() {
        let mut found = looking();
        found.has(answers());
        assert_eq!(found.asks, Asks::Nothing, "another may answer too");
        found.settle(false);
        assert_eq!(found.asks, Asks::IfItsThis);

        let mut later = looking();
        later.settle(false);
        assert_eq!(later.asks, Asks::Nothing);
        later.has(answers());
        assert_eq!(later.asks, Asks::IfItsThis);
    }

    #[test]
    fn a_question_thats_there_stays_when_one_turns_up_late() {
        let mut looking = looking();
        looking.settle(false);
        looking.settle(true);
        assert_eq!(looking.asks, Asks::IfThereIsOne);
        looking.has(answers());
        assert_eq!(looking.asks, Asks::IfThereIsOne);
        assert_eq!(looking.nearby.all().len(), 1);
    }
}
