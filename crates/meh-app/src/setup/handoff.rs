use crate::{
    look::look,
    setup::{Setup, Step, terminal_box},
    shell::{At, Shell},
    terminal::Terminal,
    ui::{self, Hangs as _, Weight, busy, field, text},
};
use gpui_kit::*;
use meh_client::harness::{Site, about};
use meh_link::{
    api::profiles::StartAgentSignIn,
    habitat::{HabitatKind, is_signed_in_on, suits_device},
    sign_in::{find_complaint, read},
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};

pub struct Handoff {
    terminal: Entity<Terminal>,
    site: &'static Site,
    page: Option<String>,
    code: Option<String>,
    sent: bool,
    show_terminal: bool,
}

impl Handoff {
    pub fn has_page(&self) -> bool {
        self.page.is_some()
    }

    pub fn sent_a_code(&self) -> bool {
        self.sent && self.code.is_none()
    }

    pub fn close(&self, cx: &App) {
        self.terminal.read(cx).close();
    }
}

impl Shell {
    pub fn handoff(&mut self) -> Option<&mut Handoff> {
        match &mut self.setup.as_mut()?.step {
            Step::Profile(adding) => adding.handoff(),
            _ => None,
        }
    }

    fn missing_here(
        &self,
        device: DeviceId,
        profile: ProfileId,
        cx: &Context<Self>,
    ) -> Option<HabitatKind> {
        let index = &self.hub.read(cx).index;
        let kind = match self.at {
            At::Thread(thread) => index.lives_in(thread)?,
            At::New(Some(project)) => index.state.habitat_of(project),
            _ => return None,
        };
        suits_device(index, kind, device).ok()?;
        (!is_signed_in_on(index, kind, device, profile)).then_some(kind)
    }

    pub fn hand_off(
        &mut self,
        harness: Harness,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
        keep: impl FnOnce(&mut Self, Result<Handoff, String>, &mut Context<Self>) + 'static,
        done: impl Fn(&mut Self, Option<String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(link) = self.link(cx) else { return };
        let profile = self.signing_in_again();
        let habitat = profile.and_then(|its| self.missing_here(worker, its, cx));
        let site = about(harness).site;
        let asked = link.ask(StartAgentSignIn {
            device: worker,
            harness,
            profile,
            habitat,
        });
        self.ask_either(asked, window, cx, move |shell, started, window, cx| {
            let terminal = match started {
                Ok(its) => cx.new(|cx| Terminal::new(link, worker, its.terminal, cx)),
                Err(error) => return keep(shell, Err(error), cx),
            };
            let mut over = false;
            cx.observe_in(&terminal, window, move |shell, terminal, window, cx| {
                if terminal.read(cx).closed {
                    if !std::mem::replace(&mut over, true) {
                        let complaint = find_complaint(site, &terminal.read(cx).text_shown());
                        done(shell, complaint, window, cx);
                    }
                } else {
                    shell.read_handoff(window, cx);
                }
                cx.notify();
            })
            .detach();
            let handoff = Handoff {
                terminal,
                site,
                page: None,
                code: None,
                sent: false,
                show_terminal: false,
            };
            keep(shell, Ok(handoff), cx);
        });
        cx.notify();
    }

    fn read_handoff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(handoff) = self.handoff().filter(|handoff| handoff.page.is_none()) else {
            return;
        };
        let shown = handoff.terminal.read(cx).text_shown();
        let Some((page, code)) = read(handoff.site, &shown) else {
            return;
        };
        cx.open_url(&page);
        let pastes = code.is_none();
        (handoff.page, handoff.code) = (Some(page), code);
        if pastes && let Some(Setup { field, .. }) = &self.setup {
            field
                .clone()
                .update(cx, |field, cx| field.focus(window, cx));
        }
    }

    pub fn send_code(&mut self, code: &str, cx: &mut Context<Self>) {
        if let Some(handoff) = self.handoff().filter(|handoff| !handoff.sent)
            && handoff.page.is_some()
            && handoff.code.is_none()
            && !code.is_empty()
        {
            handoff.sent = true;
            handoff.terminal.read(cx).enter(code);
        }
        cx.notify();
    }

    pub fn render_handoff(
        &self,
        handoff: Option<&Handoff>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut content = vec![];
        let (mut buttons, mut left) = (vec![], None);
        let typed = self.setup.as_ref().map(|setup| &setup.field);
        if let (Some(handoff), Some(typed)) = (handoff, typed) {
            match (&handoff.page, &handoff.code) {
                (None, _) => content.push(busy("Getting the page to sign in on", cx)),
                (Some(_), Some(code)) => {
                    let words = "Sign in on the page that just opened in your browser, and enter this code there.";
                    content.push(text(words, cx).into_any_element());
                    content.push(self.command_box(code.clone(), cx));
                    content.push(busy("Waiting for you to finish there", cx));
                }
                (Some(_), None) if handoff.sent => content.push(busy("Checking the code", cx)),
                (Some(_), None) => {
                    let words = "Sign in on the page that just opened in your browser. It ends with a code.";
                    content.push(text(words, cx).into_any_element());
                    content.push(field("Code", typed, cx));
                }
            }
            if handoff.show_terminal && (handoff.page.is_none() || handoff.sent) {
                content.push(terminal_box(handoff.terminal.clone()));
            }
            if let Some(page) = handoff.page.clone().filter(|_| !handoff.sent) {
                let again =
                    ui::button("open-page", "Open the page again", Weight::Quiet, cx).hangs_left();
                let again = again.on_click(cx.listener(move |_, _, _, cx| cx.open_url(&page)));
                left = Some(again.into_any_element());
                if handoff.code.is_none() {
                    let ready = !typed.read(cx).value().trim().is_empty();
                    buttons.push(self.next_button("Continue", ready, cx));
                }
            } else {
                let label = if handoff.show_terminal {
                    "Hide the terminal"
                } else {
                    "Show the terminal"
                };
                let show = ui::button("terminal", label, Weight::Quiet, cx)
                    .hangs_left()
                    .text_color(look(cx).quiet)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        if let Some(handoff) = shell.handoff() {
                            handoff.show_terminal = !handoff.show_terminal;
                        }
                        cx.notify();
                    }));
                left = Some(show.into_any_element());
            }
        } else {
            content.push(busy("Getting the page to sign in on", cx));
        }
        content.push(self.foot(left, buttons, cx));
        content
    }
}
