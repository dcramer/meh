use super::{Speech, SpeechEvent, your_words};
use crate::{
    Talk as TalkAction, composer::draft_of, keys, shell::Shell, theme::look, ui,
    ui_inspector::Named as _,
};
use gpui_kit::*;
use meh_client::tabs::Pane;
use meh_client::{drafts::Of, speech::TranscriptBuffer};
use meh_proto::speech::Trouble;
use std::time::{Duration, Instant};

const A_TAP: Duration = Duration::from_millis(300);
const LONGEST: Duration = Duration::from_secs(5 * 60);

pub struct Talk {
    draft: Of,
    generation: u64,
    written: TranscriptBuffer,
    held_since: Option<Instant>,
    is_over: bool,
    _hears: Subscription,
    _ends: Task<()>,
}

impl Shell {
    pub fn speech(&self, cx: &App) -> Entity<Speech> {
        self.hub.read(cx).speech.clone()
    }

    pub fn press_to_talk(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        if self.talk.is_some() {
            return self.stop_talking(cx);
        }
        self.close_skills(cx);
        let is_covered = self.setup.is_some()
            || self.over.is_some()
            || self.has_extension_dialog()
            || self.has_artifact_extension_dialog()
            || self.shows_trouble;
        let is_covered = is_covered || self.expired(pane, cx).is_some();
        let Some(draft) = draft_of(self.at_in(pane)).filter(|_| !is_covered) else {
            return;
        };
        let speech = self.speech(cx);
        let (is_here, is_taken) = {
            let speech = speech.read(cx);
            (speech.is_here(), speech.is_taken())
        };
        if !is_here {
            return;
        }
        if is_taken {
            return self.cant("meh is still listening in another window.", cx);
        }
        let shell = cx.weak_entity();
        let generation = self.hub.read(cx).draft_generation(&draft);
        if !speech.update(cx, |speech, cx| {
            speech.listen(shell, draft.clone(), generation, cx)
        }) {
            let why = match self.hub.read(cx).prefs.speech {
                None => "Speech to text is off. Turn it on in Settings.",
                Some(_) => {
                    "Speech to text isn't downloaded yet. Check download progress in Settings."
                }
            };
            return self.cant(why, cx);
        }
        self.composes_in(pane);
        self.let_go_of_page(cx);
        self.focus_composer(pane, window, cx);
        let written = TranscriptBuffer::over(
            self.composer_in(pane).selected_range(cx),
            &self.composer_in(pane).value(cx),
        );
        let hears = cx.subscribe_in(&speech, window, |shell, _, event, window, cx| {
            shell.heard(event, window, cx);
        });
        let ends = cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(LONGEST).await;
            let _ = shell.update(cx, Self::stop_talking);
        });
        self.talk = Some(Talk {
            draft,
            generation,
            written,
            held_since: Some(Instant::now()),
            is_over: false,
            _hears: hears,
            _ends: ends,
        });
        cx.notify();
    }

    pub fn let_go_of_talking(&mut self, cx: &mut Context<Self>) {
        let held = self.talk.as_mut().and_then(|talk| talk.held_since.take());
        if held.is_some_and(|since| since.elapsed() >= A_TAP) {
            self.stop_talking(cx);
        }
    }

    pub fn stop_talking(&mut self, cx: &mut Context<Self>) {
        if let Some(talk) = self.talk.as_mut().filter(|talk| !talk.is_over) {
            talk.is_over = true;
            self.speech(cx).read(cx).stop();
            cx.notify();
        }
    }

    pub fn take_back_what_you_said(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.speech(cx).update(cx, |speech, _| speech.give_up());
        self.write_down("", window, cx);
        self.talk = None;
        cx.notify();
    }

    pub fn cancel_talk_for(&mut self, of: &Of, cx: &mut Context<Self>) {
        if self.talk.as_ref().is_some_and(|talk| &talk.draft == of) {
            self.speech(cx).update(cx, |speech, _| speech.give_up());
            self.talk = None;
            cx.notify();
        }
    }

    fn heard(&mut self, event: &SpeechEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SpeechEvent::SoFar(said) => return self.write_down(said, window, cx),
            SpeechEvent::Text(said) => self.write_down(said, window, cx),
            SpeechEvent::Failed(trouble) => self.say_why_not(trouble, cx),
        }
        self.talk = None;
        cx.notify();
    }

    fn write_down(&mut self, said: &str, window: &mut Window, cx: &mut Context<Self>) {
        let words = your_words(cx);
        let is_stale = self
            .talk
            .as_ref()
            .is_some_and(|talk| self.hub.read(cx).draft_generation(&talk.draft) != talk.generation);
        if is_stale {
            self.speech(cx).update(cx, |speech, _| speech.give_up());
            self.talk = None;
            cx.notify();
            return;
        }
        let Some(mut talk) = self.talk.take() else {
            return;
        };
        let is_here = |pane: &Pane| draft_of(self.at_in(*pane)).as_ref() == Some(&talk.draft);
        if let Some(pane) = [Pane::Main, Pane::Split].into_iter().find(is_here) {
            let composer = self.composer_in(pane);
            composer.apply_transcript(&mut talk.written, said, &words, window, cx);
            self.talk = Some(talk);
            return self.composer_changed(pane, cx);
        }
        self.hub.update(cx, |hub, cx| {
            let typed = hub.drafts().text(&talk.draft);
            let edit = talk.written.write(said, &words, typed, typed.len());
            if edit.replace.is_empty() && edit.with.is_empty() {
                return;
            }
            let text = edit.apply(typed);
            hub.types(&talk.draft, &text, cx);
        });
        self.talk = Some(talk);
    }

    fn say_why_not(&mut self, trouble: &Trouble, cx: &mut Context<Self>) {
        match trouble {
            Trouble::NoMicrophone => self.cant("No microphone found.", cx),
            Trouble::NotAllowed | Trouble::OnlySilence => {
                self.cant(format!("meh can't hear you. {ALLOWS_IT}"), cx);
            }
            Trouble::Microphone(why) => self.failed("Couldn't use the microphone", why, cx),
            Trouble::Engine(why) => self.failed("Couldn't transcribe speech", why, cx),
        }
    }

    pub fn talks_here(&self, pane: Pane) -> Option<&'static str> {
        let talk = self.talk.as_ref()?;
        let is_here = draft_of(self.at_in(pane)).as_ref() == Some(&talk.draft);
        is_here.then_some(match talk.is_over {
            false => "Listening",
            true => "Transcribing",
        })
    }

    pub fn render_talk(&self, pane: Pane, cx: &mut Context<Self>) -> Option<AnyElement> {
        let speech = self.speech(cx);
        speech.read(cx).used(cx)?;
        let look = look(cx);
        let id = "talk";
        let press = cx.listener(move |shell, _: &MouseDownEvent, window, cx| {
            window.prevent_default();
            shell.press_to_talk(pane, window, cx);
        });
        let press_by_key = cx.listener(move |shell, event: &ClickEvent, window, cx| {
            if matches!(event, ClickEvent::Keyboard(_)) {
                shell.press_to_talk(pane, window, cx);
                shell.let_go_of_talking(cx);
            }
        });
        let talk = self.talks_here(pane).and(self.talk.as_ref());
        let button = match talk {
            None => {
                let label = format!("Hold to talk ({})", keys::that(&TalkAction));
                ui::icon_button(id, "mic", label, &self.holes, cx)
            }
            Some(talk) => div()
                .id(id)
                .role(Role::Button)
                .named(if talk.is_over {
                    "Transcribing"
                } else {
                    "Stop listening"
                })
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded(ui::corner::CONTROL)
                .bg(look.raise_3)
                .child(match talk.is_over {
                    false => speech.read(cx).meter.clone().into_any_element(),
                    true => ui::spinner(&look),
                }),
        };
        let button = button
            .on_mouse_down(MouseButton::Left, press)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|shell, _, _, cx| shell.let_go_of_talking(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|shell, _, _, cx| shell.let_go_of_talking(cx)),
            )
            .on_click(press_by_key);
        Some(button.into_any_element())
    }
}

const ALLOWS_IT: &str = if cfg!(target_os = "macos") {
    "Check Microphone in System Settings, under Privacy & Security."
} else if cfg!(windows) {
    "Check Microphone in Windows Settings, under Privacy & security."
} else {
    "Check which microphone your computer uses."
};
