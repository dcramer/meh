use crate::shell::Shell;
use gpui_kit::*;
use std::time::{Duration, Instant};

const REPEAT_FOLLOWS_RELEASE_WITHIN: Duration = Duration::from_millis(40);
const LIFTS_THE_OTHER_WITHIN: Duration = Duration::from_millis(150);
const KEY: &str = "i";
const SECONDARY: &str = if cfg!(target_os = "macos") {
    "meta"
} else {
    "control"
};

#[derive(Default)]
pub struct TalkKey {
    pub is_down: bool,
    lifts: Option<Task<()>>,
    let_go: Option<Instant>,
}

impl Shell {
    pub fn talk_key_pressed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.talk_key.lifts = None;
        if !std::mem::replace(&mut self.talk_key.is_down, true) {
            self.press_to_talk(self.composing(), window, cx);
        }
    }

    pub fn a_key_was_released(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "escape" => self.escape.release(Instant::now()),
            "enter" => self.prompt_enter_guard.release_enter(Instant::now()),
            _ => self.talk_key_was_released(key, cx),
        }
    }

    pub fn talk_key_was_released(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.talk_key.is_down {
            return;
        }
        match key {
            SECONDARY => {
                self.talk_key.let_go = Some(Instant::now());
                self.talk_key_lifted(cx);
            }
            KEY => {
                self.talk_key.lifts = Some(cx.spawn(async move |shell, cx| {
                    let timer = cx
                        .background_executor()
                        .timer(REPEAT_FOLLOWS_RELEASE_WITHIN);
                    timer.await;
                    let _ = shell.update(cx, Self::talk_key_lifted);
                }));
            }
            _ => {}
        }
    }

    pub fn modifiers_were_released(&mut self, held: Modifiers, cx: &mut Context<Self>) {
        if self.talk_key.is_down && !held.secondary(cx) {
            self.talk_key.let_go = Some(Instant::now());
            self.talk_key_lifted(cx);
        }
    }

    pub fn talk_key_lifted(&mut self, cx: &mut Context<Self>) {
        self.talk_key.lifts = None;
        if std::mem::take(&mut self.talk_key.is_down) {
            self.let_go_of_talking(cx);
        }
    }

    pub fn takes_while_talking(
        &mut self,
        pressed: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let holds_the_talk_key = self.talk.is_some() && pressed.modifiers.secondary(cx);
        match &*pressed.key {
            "escape" if holds_the_talk_key => {
                self.take_back_what_you_said(window, cx);
                true
            }
            KEY => {
                let let_go = self.talk_key.let_go;
                let_go.is_some_and(|at| at.elapsed() < LIFTS_THE_OTHER_WITHIN)
            }
            _ => false,
        }
    }
}
