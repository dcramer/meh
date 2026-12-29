use crate::{
    app_state::Status,
    settings::is_slow,
    setup::{
        Setup, Step,
        first_run::{answer, chevron, group},
    },
    shell::Shell,
    theme::look,
    ui::{self, Hangs as _, Weight, sentence, text},
};
use gpui_kit::*;
use meh_client::{devices, formatting, link};
use meh_desktop::{
    gateway_migration, setup,
    update_retry::{Here, UpdateRetry},
    wsl,
};
use meh_link::{
    api::Index,
    client::{ClientError, Paired},
    keys::DeviceKey,
};
use meh_proto::id::DeviceId;
use std::collections::BTreeMap;

pub struct Bring {
    there: Paired,
    key: DeviceKey,
    wsl: Option<wsl::InWsl>,
    has: Option<String>,
    asks: Asks,
    doing: Doing,
    updating: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    WhatItsFor,
    WhatToUse,
    ToReplace,
    AboutOld,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Doing {
    Nothing,
    Moving,
    Joining,
    Letting,
}

impl Bring {
    pub fn can_move(&self) -> bool {
        self.doing == Doing::Nothing
            && matches!(
                (&self.has, self.asks),
                (None, Asks::WhatToUse) | (_, Asks::ToReplace)
            )
    }
}

impl Shell {
    pub fn is_connected(&self, cx: &App) -> bool {
        let hub = self.hub.read(cx);
        hub.link.is_some() && hub.status == Status::Online
    }

    pub fn ask_what_to_bring(
        &mut self,
        there: Paired,
        key: DeviceKey,
        wsl: Option<wsl::InWsl>,
        index: &Index,
        cx: &mut Context<Self>,
    ) {
        let now = self.link(cx).map(|link| link.paired().gateway);
        if now == Some(there.gateway) {
            let words = format!(
                "That's {}, the gateway this app uses.",
                self.hub.read(cx).gateway_name()
            );
            self.forget_there(there, key, cx);
            return self.setup_failed(words, cx);
        }
        let has = devices::own_settings(index, there.gateway);
        let is_shut_in = self.hub.read(cx).is_shut_in();
        let Some(setup) = &mut self.setup else {
            return self.forget_there(there, key, cx);
        };
        (setup.waiting, setup.trouble) = (false, None);
        setup.step = Step::Bring(Box::new(Bring {
            there,
            key,
            wsl,
            has,
            asks: match setup.is_a_device && !is_shut_in {
                true => Asks::WhatItsFor,
                false => Asks::WhatToUse,
            },
            doing: Doing::Nothing,
            updating: None,
        }));
        cx.notify();
    }

    pub fn forget_there(&self, there: Paired, key: DeviceKey, cx: &App) {
        self.hub
            .read(cx)
            .runtime()
            .spawn(link::forget_this_app(there, key));
    }

    pub fn leave_bring(&mut self, cx: &App) {
        if let Some(Setup {
            step: Step::Bring(bring),
            ..
        }) = &self.setup
            && bring.doing == Doing::Nothing
        {
            self.forget_there(bring.there.clone(), bring.key.clone(), cx);
        }
    }

    fn bring(&mut self) -> Option<&mut Bring> {
        match &mut self.setup.as_mut()?.step {
            Step::Bring(bring) => Some(bring),
            _ => None,
        }
    }

    fn catches_up(&self, cx: &mut Context<Self>) -> UpdateRetry {
        let (updating, mut told) = tokio::sync::mpsc::unbounded_channel();
        let id = self.setup.as_ref().map(|setup| setup.id);
        cx.spawn(async move |shell, cx| {
            while let Some(name) = told.recv().await {
                let shown = shell.update(cx, |shell, cx| {
                    let is_same = shell.setup.as_ref().map(|setup| setup.id) == id;
                    if let Some(bring) = shell.bring().filter(|_| is_same) {
                        bring.updating = name;
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();
        UpdateRetry {
            here: self.those_here(cx),
            updating,
        }
    }

    fn those_here(&self, cx: &App) -> BTreeMap<DeviceId, Here> {
        let new = match self.setup.as_ref().map(|setup| &setup.step) {
            Some(Step::Bring(bring)) => bring.wsl.as_ref(),
            _ => None,
        };
        let in_wsl = new.into_iter().chain(self.hub.read(cx).prefs.wsl.as_ref());
        let in_wsl = in_wsl.map(|it| (it.gateway, Here::Wsl(it.system.clone())));
        let own = setup::worker_here().map(|own| (own, Here::ThisComputer));
        in_wsl.chain(own).collect()
    }

    fn ask_next(&mut self, asks: Asks, cx: &mut Context<Self>) {
        if let Some(setup) = &mut self.setup {
            setup.trouble = None;
        }
        if let Some(bring) = self.bring() {
            bring.asks = asks;
        }
        cx.notify();
    }

    fn leave_old_alone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bring) = self.bring() else { return };
        let there = (bring.there.clone(), bring.key.clone(), bring.wsl.clone());
        self.use_what_is_there(there, window, cx);
    }

    fn keep_old_as_worker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else {
            return self.setup_failed("This app isn't connected to your gateway.".into(), cx);
        };
        let old = self.hub.read(cx).gateway_name();
        let catches_up = self.catches_up(cx);
        let Some(bring) = self.bring() else { return };
        bring.doing = Doing::Joining;
        let there = (bring.there.clone(), bring.key.clone(), bring.wsl.clone());
        if let Some(setup) = &mut self.setup {
            setup.trouble = None;
        }
        let asked =
            gateway_migration::become_worker(&link, there.0.clone(), there.1.clone(), catches_up);
        self.ask_either(asked, window, cx, move |shell, joined, window, cx| {
            let new = there.0.gateway_name.clone();
            match joined {
                Ok(_) => {
                    shell.use_what_is_there(there, window, cx);
                    shell.done_unseen(format!("{old} runs threads for {new} now"), cx);
                }
                Err(why) => {
                    let what = format!("Couldn't join {new}");
                    match shell.bring() {
                        Some(bring) => {
                            bring.doing = Doing::Nothing;
                            shell.setup_failed(format!("{what}. {}", sentence(&why)), cx);
                        }
                        None => {
                            shell.forget_there(there.0, there.1, cx);
                            shell.failed(what, &why, cx)
                        }
                    }
                }
            }
        });
        cx.notify();
    }

    fn let_it_join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else {
            return self.setup_failed("This app isn't connected to your gateway.".into(), cx);
        };
        let gateway = self.hub.read(cx).gateway_name();
        let catches_up = self.catches_up(cx);
        let Some(bring) = self.bring() else { return };
        bring.doing = Doing::Letting;
        let (there, key) = (bring.there.clone(), bring.key.clone());
        let system = bring.wsl.as_ref().map(|wsl| wsl.system.clone());
        let name = there.gateway_name.clone();
        if let Some(setup) = &mut self.setup {
            setup.trouble = None;
        }
        let asked = gateway_migration::let_join(&link, there, key, catches_up);
        self.ask_either(asked, window, cx, move |shell, joined, window, cx| {
            let is_open = shell.bring().is_some();
            match joined {
                Ok(device) => {
                    if let Some(system) = system {
                        let new = wsl::Awake { device, system };
                        shell
                            .hub
                            .update(cx, |hub, cx| hub.keep_new_one_awake(new, cx));
                    }
                    if is_open {
                        shell.show_joined(device, window, cx);
                    } else {
                        shell.done_unseen(format!("{name} runs threads for {gateway} now"), cx);
                    }
                }
                Err(why) => {
                    let what = format!("Couldn't join {gateway}");
                    match shell.bring() {
                        Some(bring) => {
                            bring.doing = Doing::Nothing;
                            shell.setup_failed(format!("{what}. {}", sentence(&why)), cx);
                        }
                        None => shell.failed(what, &why, cx),
                    }
                }
            }
        });
        cx.notify();
    }

    fn who_else_uses_it(&self, cx: &App) -> Vec<String> {
        let hub = self.hub.read(cx);
        let own = hub.link.as_ref().map(|link| link.paired().device);
        let gateway = hub.link.as_ref().map(|link| link.paired().gateway);
        let devices = hub.index.state.devices.iter();
        let others = devices.filter(|(id, _)| Some(**id) != own && Some(**id) != gateway);
        others.map(|(_, device)| device.name.clone()).collect()
    }

    fn use_what_is_there(
        &mut self,
        (there, key, wsl): (Paired, DeviceKey, Option<wsl::InWsl>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shares = self.setup.as_ref().and_then(|setup| setup.shares);
        let mut setup = Setup::again(&self.hub, window, cx);
        (setup.shares, setup.waiting) = (shares.or(setup.shares), true);
        self.setup = Some(setup);
        self.switch_to(there, key, wsl, cx);
    }

    pub(super) fn move_everything(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else {
            return self.setup_failed("This app isn't connected to your gateway.".into(), cx);
        };
        let old = self.hub.read(cx).gateway_name();
        let catches_up = self.catches_up(cx);
        self.hub.update(cx, |hub, _| hub.cancels_move = false);
        let Some(bring) = self.bring() else { return };
        bring.doing = Doing::Moving;
        let (there, key, wsl) = (bring.there.clone(), bring.key.clone(), bring.wsl.clone());
        if let Some(setup) = &mut self.setup {
            setup.trouble = None;
        }
        let asked = gateway_migration::move_out(&link, there.clone(), key, catches_up);
        let before = link.paired().clone();
        cx.spawn(async move |shell, cx| {
            let moved = asked.await;
            let _ = shell.update(cx, |shell, cx| match moved {
                Ok(moved) => {
                    let mut now = before.with(&moved);
                    for address in there.addresses.iter().rev() {
                        now.is_now_at(address.clone());
                    }
                    let name = now.gateway_name.clone();
                    shell.hub.update(cx, |hub, cx| hub.reconnect(now, wsl, cx));
                    if shell.bring().is_some() {
                        shell.setup = None;
                    }
                    shell.done_unseen(format!("{name} is your gateway now"), cx);
                    cx.notify();
                }
                Err(error) => shell.didnt_move(&error, &old, cx),
            });
        })
        .detach();
        cx.notify();
    }

    fn didnt_move(&mut self, error: &ClientError, old: &str, cx: &mut Context<Self>) {
        let still = match error {
            ClientError::Lost => {
                format!("If the move didn't finish, {old} is still your gateway.")
            }
            _ => format!("Nothing moved, and {old} is still your gateway."),
        };
        let why = format!("{} {still}", sentence(&error.to_string()));
        let was_cancelled = self.hub.read(cx).cancels_move;
        match self.bring() {
            Some(bring) => {
                bring.doing = Doing::Nothing;
                if was_cancelled {
                    return cx.notify();
                }
                self.setup_failed(why, cx);
            }
            None if was_cancelled => {}
            None => self.failed("Couldn't move your gateway", &why, cx),
        }
    }

    pub fn render_bring(&self, bring: &Bring, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let (new, old) = (&bring.there.gateway_name, self.hub.read(cx).gateway_name());
        let title = match (&bring.has, bring.asks) {
            (_, Asks::WhatItsFor) => format!("{new} is a gateway itself"),
            (_, Asks::AboutOld) => format!("Should {old} keep running threads?"),
            (Some(_), Asks::WhatToUse) => format!("{new} has its own settings"),
            (Some(_), Asks::ToReplace) => format!("Replace what's on {new}?"),
            (None, _) => format!("Make {new} your gateway?"),
        };
        if bring.doing != Doing::Nothing {
            let look = look(cx);
            let words = match (&bring.updating, bring.doing) {
                (Some(name), _) => {
                    format!("Updating mehd on {name} first. It starts again, which takes a moment.")
                }
                (None, Doing::Joining) => format!("Connecting {old} to {new}"),
                (None, Doing::Letting) => format!("Connecting {new} to {old}"),
                _ => format!("Moving everything to {new}. {old} keeps it all until that's done."),
            };
            let slow = self.hub.read(cx).index.slow_move.as_ref();
            let slow = slow.filter(|slow| slow.to == bring.there.gateway);
            let slow = slow.map(|_| is_slow(new));
            let foot = slow.is_some().then(|| {
                let cancel = self.cancels_the_move(cx);
                div().flex().justify_end().child(cancel).into_any_element()
            });
            let words = text(words, cx).text_color(look.text);
            let line = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(ui::spinner(&look))
                .child(words);
            let line = div()
                .child(line)
                .children(slow.map(|slow| text(slow, cx).pl(px(21.))));
            let content = [line.into_any_element()].into_iter().chain(foot);
            return (title, content.collect());
        }
        let cancel = ui::button("cancel-bring", "Cancel", Weight::Quiet, cx)
            .text_color(look(cx).quiet)
            .on_click(cx.listener(|shell, _, window, cx| shell.close_setup(window, cx)));
        let foot = || div().flex().flex_wrap().items_center().gap(px(8.));
        if bring.asks == Asks::WhatItsFor {
            let has = bring.has.as_deref().map_or_else(
                || format!("It can't join {old} while it's a gateway."),
                |has| format!("It has {has}, so it can't just join {old}."),
            );
            let join = format!("Let it join {old}");
            let joins = "Its threads, projects and the agents signed in there come along. The rest of its settings and its keys are deleted.";
            let join = answer("let-join", join, joins, false, cx)
                .child(chevron(cx))
                .on_click(cx.listener(|shell, _, window, cx| shell.let_it_join(window, cx)));
            let uses = format!("Make {new} your gateway");
            let use_it = answer(
                "use-it",
                uses,
                "You decide next what moves there.",
                false,
                cx,
            )
            .child(chevron(cx))
            .on_click(cx.listener(|shell, _, _, cx| shell.ask_next(Asks::WhatToUse, cx)));
            let foot = foot().child(div().flex_1()).child(cancel);
            let content = vec![
                text(has, cx).into_any_element(),
                group(vec![join, use_it]).into_any_element(),
                foot.into_any_element(),
            ];
            return (title, content);
        }
        if bring.asks == Asks::AboutOld {
            let others = self.who_else_uses_it(cx);
            let joins = "Its threads, projects and the agents signed in there come along. The rest of its settings are deleted. Threads that used an API key or a sign-in made for every device can't go on.".to_owned();
            let join = answer("join", format!("Yes, for {new}"), joins, false, cx)
                .child(chevron(cx))
                .on_click(cx.listener(|shell, _, window, cx| shell.keep_old_as_worker(window, cx)));
            let stays = "It stays a gateway of its own, with its threads and settings. You can go back to it.".to_owned();
            let stay = answer("stay", "No, leave it as it is", stays, false, cx)
                .child(chevron(cx))
                .on_click(cx.listener(|shell, _, window, cx| shell.leave_old_alone(window, cx)));
            let mut content = vec![group(vec![join, stay]).into_any_element()];
            if !others.is_empty() {
                let words = format!(
                    "{} {} {old} as the gateway too. If {old} joins {new}, you'll have to add {} there yourself.",
                    formatting::all(&others),
                    if others.len() == 1 { "uses" } else { "use" },
                    if others.len() == 1 { "it" } else { "them" },
                );
                content.push(text(words, cx).into_any_element());
            }
            let back = ui::button("back-to-choice", "Back", Weight::Plain, cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.ask_next(Asks::WhatToUse, cx)));
            content.push(
                foot()
                    .child(back)
                    .child(div().flex_1())
                    .child(cancel)
                    .into_any_element(),
            );
            return (title, content);
        }
        if let (Some(has), Asks::WhatToUse) = (&bring.has, bring.asks) {
            let words =
                format!("It has {has}. Two sets of settings can't be combined, so choose one.");
            let use_it = answer(
                "use-theirs",
                format!("Use what's on {new}"),
                format!("Nothing from {old}'s settings comes along."),
                false,
                cx,
            )
            .child(chevron(cx))
            .on_click(cx.listener(|shell, _, _, cx| shell.ask_next(Asks::AboutOld, cx)));
            let replace = answer(
                "replace",
                format!("Replace it with what's on {old}…"),
                format!("Everything on {old} moves to {new}."),
                false,
                cx,
            )
            .child(chevron(cx))
            .on_click(cx.listener(|shell, _, _, cx| shell.ask_next(Asks::ToReplace, cx)));
            let content = vec![
                text(words, cx).into_any_element(),
                group(vec![use_it, replace]).into_any_element(),
                foot()
                    .child(div().flex_1())
                    .child(cancel)
                    .into_any_element(),
            ];
            return (title, content);
        }
        let fact = |label: String, words: String| {
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().font_weight(FontWeight::MEDIUM).child(label))
                .child(text(words, cx))
                .into_any_element()
        };
        let mut content = vec![];
        if let Some(has) = &bring.has {
            content.push(fact(
                format!("Deleted from {new}"),
                format!(
                    "{has}, with its settings, API keys and sign-ins. Its threads stay. Clients and devices that use it have to be added again."
                ),
            ));
        }
        content.push(fact(
            format!("Moves to {new}"),
            "Settings, API keys, sign-ins, projects and the list of threads.".into(),
        ));
        content.push(fact(
            format!("Stays on {old}"),
            format!("Its threads and their code. It keeps running threads, now for {new}."),
        ));
        content.push(
            text(
                format!("{new} has to stay on. No thread can run on either one during the move."),
                cx,
            )
            .into_any_element(),
        );
        let replaces = bring.asks == Asks::ToReplace;
        let other = match replaces {
            true => ui::button("dont-replace", "Back", Weight::Plain, cx)
                .on_click(cx.listener(|shell, _, _, cx| shell.ask_next(Asks::WhatToUse, cx))),
            false => ui::button("start-fresh", "Start fresh instead", Weight::Quiet, cx)
                .hangs_left()
                .text_color(look(cx).quiet)
                .on_click(cx.listener(|shell, _, _, cx| shell.ask_next(Asks::AboutOld, cx))),
        };
        let go = match replaces {
            true => "Replace and move".to_owned(),
            false => format!("Move to {new}"),
        };
        let go = ui::button("move-everything", go, Weight::Main, cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.move_everything(cx)));
        content.push(
            foot()
                .child(other)
                .child(div().flex_1())
                .child(cancel)
                .child(go)
                .into_any_element(),
        );
        (title, content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::DeviceId;
    use std::prelude::v1::test;

    fn bring(has: Option<&str>, asks: Asks, doing: Doing) -> Bring {
        let key = DeviceKey::generate();
        Bring {
            there: Paired {
                gateway: DeviceId::made_at(1),
                gateway_key: key.public(),
                gateway_name: "atlas".into(),
                device: DeviceId::made_at(2),
                addresses: vec![],
                certificate: meh_link::pairing::Bytes(vec![]),
            },
            key,
            wsl: None,
            has: has.map(str::to_owned),
            asks,
            doing,
            updating: None,
        }
    }

    #[test]
    fn bring_only_moves_on_the_final_confirmation_screen() {
        assert!(!bring(None, Asks::WhatItsFor, Doing::Nothing).can_move());
        assert!(!bring(None, Asks::AboutOld, Doing::Nothing).can_move());
        assert!(bring(None, Asks::WhatToUse, Doing::Nothing).can_move());
        assert!(bring(None, Asks::ToReplace, Doing::Nothing).can_move());
        assert!(!bring(Some("2 projects"), Asks::WhatItsFor, Doing::Nothing).can_move());
        assert!(!bring(Some("2 projects"), Asks::WhatToUse, Doing::Nothing).can_move());
        assert!(!bring(Some("2 projects"), Asks::AboutOld, Doing::Nothing).can_move());
        assert!(bring(Some("2 projects"), Asks::ToReplace, Doing::Nothing).can_move());
        assert!(!bring(None, Asks::WhatToUse, Doing::Moving).can_move());
        assert!(!bring(Some("2 projects"), Asks::ToReplace, Doing::Joining).can_move());
    }
}
