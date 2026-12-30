use crate::{
    app_state::Status,
    setup::{Step, terminal_box},
    shell::{At, Shell},
    terminal::Terminal,
    theme::look,
    ui::{self, Hangs as _, Weight, busy, field, text},
};
use gpui_kit::*;
use meh_client::{actions::Ended, agent_sign_in::AgentSignIn, sign_ins};
use meh_link::{
    api::profiles::{AgentSignInIs, EndAgentSignIn, SignInToAgent},
    habitat::HabitatKind,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};

pub struct Handoff {
    its: AgentSignIn,
    terminal: Option<Entity<Terminal>>,
}

impl Handoff {
    pub fn new(profile: ProfileId, harness: Harness) -> Self {
        Self {
            its: AgentSignIn::new(profile, harness),
            terminal: None,
        }
    }

    pub fn is(&self) -> &AgentSignInIs {
        self.its.is()
    }
}

impl Shell {
    fn handoff(&mut self) -> Option<&mut Handoff> {
        match &mut self.setup.as_mut()?.step {
            Step::Profile(adding) => adding.handoff(),
            _ => None,
        }
    }

    fn handoff_of(&mut self, profile: ProfileId) -> Option<&mut Handoff> {
        self.handoff().filter(|its| its.its.profile == profile)
    }

    fn missing_here(
        &self,
        device: DeviceId,
        profile: ProfileId,
        cx: &Context<Self>,
    ) -> Option<HabitatKind> {
        let index = &self.hub.read(cx).index;
        let kind = match self.at {
            At::Thread(thread) => index.thread_habitat(thread)?,
            At::New(Some(project)) => index.state.effective_habitat(project, device),
            _ => return None,
        };
        sign_ins::lacks(index, kind, device, profile)
    }

    pub fn hand_off(
        &mut self,
        (profile, harness): (ProfileId, Harness),
        device: DeviceId,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let signs_in = SignInToAgent {
            profile,
            device,
            harness,
            group,
            habitat: self.missing_here(device, profile, cx),
        };
        let hub = self.hub.clone();
        let doing = hub.update(cx, |hub, cx| hub.does(signs_in, cx));
        cx.spawn_in(window, async move |shell, cx| {
            let begun = doing.ended().await;
            doing.is_heard();
            let Some(begun) = begun else {
                let _ = shell.update(cx, |shell, cx| {
                    if shell.handoff_of(profile).is_some() {
                        shell.asks_which_again(cx);
                    }
                });
                return;
            };
            let run = begun.as_ref().ok().map(|run| **run);
            let is_followed = shell.update_in(cx, |shell, window, cx| {
                shell.handoff_began(profile, begun, window, cx)
            });
            if let Some(run) = run.filter(|_| !is_followed.unwrap_or(false)) {
                let ending = EndAgentSignIn { profile, run };
                hub.update(cx, |hub, _| hub.board.ends_agent_sign_in(ending));
            }
        })
        .detach();
    }

    fn handoff_began(
        &mut self,
        profile: ProfileId,
        begun: Ended<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(handoff) = self.handoff_of(profile) else {
            return false;
        };
        match begun {
            Ok(run) => {
                handoff.its.has_begun(*run);
                self.follow_handoff(window, cx);
            }
            Err(why) => self.handoff_ended(Err(why.words()), window, cx),
        }
        cx.notify();
        true
    }

    pub fn follow_handoff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.clone();
        let hub = hub.read(cx);
        let Some(handoff) = self.handoff() else {
            return;
        };
        if hub.status != Status::Online {
            return handoff.its.is_cut_off();
        }
        if !handoff.its.moves_on(&hub.index) {
            return;
        }
        let refused = handoff.its.refused_the_code(&hub.index.state);
        match handoff.is().clone() {
            AgentSignInIs::Open { url, code, .. } => {
                handoff.terminal = None;
                cx.open_url(&url);
                let Some(setup) = &mut self.setup else { return };
                setup.trouble =
                    refused.map(|why| format!("{why} Use the one from the page that just opened."));
                if code.is_none() {
                    setup.field.clone().update(cx, |field, cx| {
                        field.set_value("", window, cx);
                        field.focus(window, cx);
                    });
                }
            }
            AgentSignInIs::Done { profile } => self.handoff_ended(Ok(profile), window, cx),
            AgentSignInIs::Failed { why } => self.handoff_ended(Err(why), window, cx),
            AgentSignInIs::Installing
            | AgentSignInIs::Starting
            | AgentSignInIs::Checking
            | AgentSignInIs::Unknown => {}
        }
        cx.notify();
    }

    pub fn end_handoff(&mut self, cx: &mut Context<Self>) {
        if let Some(ending) = self.handoff().and_then(|its| its.its.ends()) {
            self.hub
                .update(cx, |hub, _| hub.board.ends_agent_sign_in(ending));
        }
    }

    pub fn send_code(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        if code.is_empty() {
            return;
        }
        let Some(sends) = self.handoff().and_then(|its| its.its.sends(code)) else {
            return;
        };
        let profile = sends.profile;
        self.does_then(sends, window, cx, move |shell, sent, _, _| {
            if !matches!(sent, Some(Ok(_)))
                && let Some(handoff) = shell.handoff_of(profile)
            {
                handoff.its.couldnt_send();
                if let (Some(Err(why)), Some(setup)) = (sent, &mut shell.setup) {
                    setup.trouble = Some(why.words());
                }
            }
            Ok(())
        });
    }

    fn show_the_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live(cx) else { return };
        let Some(handoff) = self.handoff() else {
            return;
        };
        if handoff.terminal.take().is_some() {
            return cx.notify();
        }
        let profile = handoff.its.profile;
        let index = &self.hub.read(cx).index;
        let its = index.agent_sign_ins.get(&profile);
        let Some((device, id)) = its.and_then(|its| Some((its.device, its.terminal.clone()?)))
        else {
            return;
        };
        let terminal = cx.new(|cx| Terminal::new(&live, device, id, cx));
        if let Some(handoff) = self.handoff() {
            handoff.terminal = Some(terminal);
        }
        cx.notify();
    }

    pub fn render_handoff(&self, handoff: &Handoff, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(typed) = self.setup.as_ref().map(|setup| &setup.field) else {
            return vec![];
        };
        let mut content = vec![];
        let mut buttons = vec![];
        let left = match handoff.is() {
            AgentSignInIs::Open { url, code, .. } => {
                let words = match code {
                    Some(_) => {
                        "Sign in on the page that just opened in your browser, and enter this code there."
                    }
                    None => {
                        "Sign in on the page that just opened in your browser. It ends with a code."
                    }
                };
                content.push(text(words, cx).into_any_element());
                match code {
                    Some(code) => {
                        content.push(self.command_box(code.clone(), cx));
                        content.push(busy("Waiting for you to finish there", cx));
                    }
                    None => {
                        content.push(field("Code", typed, cx));
                        let ready = !typed.read(cx).value().trim().is_empty();
                        buttons.push(self.next_button("Continue", ready, cx));
                    }
                }
                let url = url.clone();
                ui::button("open-page", "Open the page again", Weight::Quiet, cx)
                    .hangs_left()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
            }
            is => {
                content.push(match is {
                    AgentSignInIs::Checking => busy("Checking the code", cx),
                    _ => busy("Getting the page to sign in on", cx),
                });
                if let Some(terminal) = &handoff.terminal {
                    content.push(terminal_box(terminal.clone()));
                }
                let label = match handoff.terminal {
                    Some(_) => "Hide the terminal",
                    None => "Show the terminal",
                };
                ui::button("terminal", label, Weight::Quiet, cx)
                    .hangs_left()
                    .text_color(look(cx).quiet)
                    .on_click(cx.listener(|shell, _, _, cx| shell.show_the_terminal(cx)))
            }
        };
        content.push(self.foot(Some(left.into_any_element()), buttons, cx));
        content
    }
}
