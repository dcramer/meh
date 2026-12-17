use crate::{
    first_run::{answer, chevron, group},
    hub::Status,
    look::look,
    setup::{Setup, Step, text},
    shell::{Shell, sentence},
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{devices, link, wsl};
use meh_link::{
    api::Index,
    client::{ClientError, Paired},
    keys::DeviceKey,
};
use meh_proto::thread::Mark;

pub struct Bring {
    there: Paired,
    key: DeviceKey,
    wsl: Option<wsl::InWsl>,
    has: Option<String>,
    replaces: bool,
    is_moving: bool,
}

impl Bring {
    fn name(&self) -> &str {
        &self.there.gateway_name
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
        let Some(setup) = &mut self.setup else {
            return self.forget_there(there, key, cx);
        };
        (setup.waiting, setup.trouble) = (false, None);
        setup.step = Step::Bring(Box::new(Bring {
            there,
            key,
            wsl,
            has,
            replaces: false,
            is_moving: false,
        }));
        cx.notify();
    }

    fn forget_there(&self, there: Paired, key: DeviceKey, cx: &App) {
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
            && !bring.is_moving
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

    fn use_what_is_there(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bring) = self.bring() else { return };
        let (there, key, wsl) = (bring.there.clone(), bring.key.clone(), bring.wsl.clone());
        let shares = self.setup.as_ref().and_then(|setup| setup.shares);
        let mut setup = Setup::again(&self.hub, window, cx);
        (setup.shares, setup.waiting) = (shares.or(setup.shares), true);
        self.setup = Some(setup);
        self.switch_to(there, key, wsl, cx);
    }

    fn move_everything(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else {
            return self.setup_failed("This app isn't connected to your gateway.".into(), cx);
        };
        let old = self.hub.read(cx).gateway_name();
        let Some(bring) = self.bring() else { return };
        bring.is_moving = true;
        let (there, key, wsl) = (bring.there.clone(), bring.key.clone(), bring.wsl.clone());
        if let Some(setup) = &mut self.setup {
            setup.trouble = None;
        }
        let asked = link.move_out(there.clone(), key);
        let before = link.paired().clone();
        cx.spawn(async move |shell, cx| {
            let moved = asked.await;
            let _ = shell.update(cx, |shell, cx| match moved {
                Ok(moved) => {
                    let mut now = before.with(&moved);
                    for address in there.addresses.iter().rev() {
                        now.addresses.retain(|known| known != address);
                        now.addresses.insert(0, address.clone());
                    }
                    let name = now.gateway_name.clone();
                    shell.hub.update(cx, |hub, cx| hub.moved_to(now, wsl, cx));
                    if shell.bring().is_some() {
                        shell.setup = None;
                    }
                    shell.reopen(cx);
                    shell.toast(format!("{name} is your gateway now"), None, cx);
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
        let words = format!("{} {still}", sentence(&error.to_string()));
        match self.bring() {
            Some(bring) => {
                bring.is_moving = false;
                self.setup_failed(words, cx);
            }
            None => self.toast(words, None, cx),
        }
    }

    pub fn render_bring(&self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let Some(Setup {
            step: Step::Bring(bring),
            ..
        }) = &self.setup
        else {
            return (String::new(), vec![]);
        };
        let (new, old) = (bring.name(), self.hub.read(cx).gateway_name());
        let title = match (&bring.has, bring.replaces) {
            (Some(_), false) => format!("{new} has its own settings"),
            (Some(_), true) => format!("Replace what's on {new}?"),
            (None, _) => format!("Make {new} your gateway?"),
        };
        if bring.is_moving {
            let look = look(cx);
            let words =
                format!("Moving everything to {new}. {old} keeps it all until that's done.");
            let line = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(ui::mark(Mark::Running, "moving", &look))
                .child(text(words, cx));
            return (title, vec![line.into_any_element()]);
        }
        let cancel = ui::button("cancel-bring", "Cancel", Weight::Quiet, cx)
            .text_color(look(cx).quiet)
            .on_click(cx.listener(|shell, _, window, cx| shell.close_setup(window, cx)));
        let foot = || div().flex().flex_wrap().items_center().gap(px(8.));
        if let (Some(has), false) = (&bring.has, bring.replaces) {
            let words =
                format!("It has {has}. Two sets of settings can't be combined, so choose one.");
            let use_it = answer(
                "use-theirs",
                format!("Use what's on {new}"),
                format!("{old} keeps its own, and you can go back to it."),
                false,
                cx,
            )
            .child(chevron(cx))
            .on_click(cx.listener(|shell, _, window, cx| shell.use_what_is_there(window, cx)));
            let replace = answer(
                "replace",
                format!("Replace it with what's on {old}…"),
                format!("Everything on {old} moves to {new}."),
                false,
                cx,
            )
            .child(chevron(cx))
            .on_click(cx.listener(|shell, _, _, cx| {
                if let Some(bring) = shell.bring() {
                    bring.replaces = true;
                }
                cx.notify();
            }));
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
                    "{has}, with its settings, API keys and sign-ins. Its threads stay. Apps and devices that use it have to be added again."
                ),
            ));
        }
        content.push(fact(
            format!("Moves to {new}"),
            "Settings, API keys, sign-ins, projects and the list of threads.".into(),
        ));
        content.push(fact(
            format!("Stays on {old}"),
            format!("Its threads and their code. {old} keeps running them, now for {new}."),
        ));
        content.push(
            text(
                format!("{new} has to stay on. No thread can run on either one during the move."),
                cx,
            )
            .into_any_element(),
        );
        let other = match bring.replaces {
            true => ui::button("dont-replace", "Back", Weight::Plain, cx).on_click(cx.listener(
                |shell, _, _, cx| {
                    if let Some(setup) = &mut shell.setup {
                        setup.trouble = None;
                    }
                    if let Some(bring) = shell.bring() {
                        bring.replaces = false;
                    }
                    cx.notify();
                },
            )),
            false => ui::button("start-fresh", "Start fresh instead", Weight::Quiet, cx)
                .text_color(look(cx).quiet)
                .on_click(cx.listener(|shell, _, window, cx| shell.use_what_is_there(window, cx))),
        };
        let go = match bring.replaces {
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
