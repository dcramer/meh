use crate::{app_state::Status, shell::Shell};
use gpui_kit::*;
use meh_client::tabs::Pane;
use meh_proto::id::ThreadId;
use std::time::{Duration, Instant};

const AGAIN_WITHIN: Duration = Duration::from_secs(3);
const FIRST_REPEAT_WITHIN: Duration = Duration::from_millis(1200);
const REPEAT_FOLLOWS_RELEASE_WITHIN: Duration = Duration::from_millis(20);

#[derive(Default)]
pub struct EscapeKey {
    pressed: Option<Instant>,
    released: Option<Instant>,
    asked: Option<Asked>,
}

struct Asked {
    thread: ThreadId,
    _forgets: Task<()>,
}

impl EscapeKey {
    fn is_a_new_press(&mut self, now: Instant) -> bool {
        let within = |since: Option<Instant>, most| {
            since.is_some_and(|since| now.duration_since(since) < most)
        };
        let is_down = within(self.pressed, FIRST_REPEAT_WITHIN);
        let is_repeat = within(self.released, REPEAT_FOLLOWS_RELEASE_WITHIN);
        self.pressed = Some(now);
        !is_down && !is_repeat
    }

    pub fn release(&mut self, now: Instant) {
        self.pressed = None;
        self.released = Some(now);
    }

    pub fn asked_for(&self) -> Option<ThreadId> {
        self.asked.as_ref().map(|asked| asked.thread)
    }

    pub fn asks_to_stop(&self, thread: ThreadId) -> bool {
        self.asked_for() == Some(thread)
    }

    pub fn forget_to_ask(&mut self) {
        self.asked = None;
    }
}

impl Shell {
    pub fn escape(&mut self, from: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.escape.is_a_new_press(Instant::now()) {
            return;
        }
        tracing::info!(from, "Esc was pressed");
        if self.close_whats_open(window, cx) {
            return self.escape.forget_to_ask();
        }
        let Some(thread) = self.stoppable_by_key(window, cx) else {
            return;
        };
        if self.escape.asks_to_stop(thread) {
            self.escape.forget_to_ask();
            self.stop(thread, cx);
        } else {
            let forgets = cx.spawn(async move |shell, cx| {
                cx.background_executor().timer(AGAIN_WITHIN).await;
                let _ = shell.update(cx, |shell, cx| {
                    shell.escape.forget_to_ask();
                    cx.notify();
                });
            });
            self.escape.asked = Some(Asked {
                thread,
                _forgets: forgets,
            });
        }
        cx.notify();
    }

    fn close_whats_open(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.cancel_tab_drag(window, cx) {
            return true;
        }
        if self.over.is_none() && self.close_extension_dialog(window, cx) {
            return true;
        }
        if self.over.is_none() && self.close_artifact_extension_dialog(window, cx) {
            return true;
        }
        if self.over.is_some() || self.setup.is_some() {
            self.dismiss(window, cx);
            return true;
        }
        if self.close_pairing_approval(window, cx) {
            return true;
        }
        if self.is_on_native_page(cx) {
            if self.clear_page_search(window, cx) {
                return true;
            }
            if self.go_back_in_page(window, cx) {
                return true;
            }
        }
        if self.fields.stops_typing() {
            self.focus_main(window, cx);
            cx.notify();
            return true;
        }
        if self.talk.is_some() {
            self.take_back_what_you_said(window, cx);
            return true;
        }
        if self.step_back_from_settings(window, cx) {
            return true;
        }
        let pane = self.composing();
        let is_shown = pane == Pane::Split || !self.is_conversation_covered(window);
        if let Some(page) = self.page_in(pane).filter(|_| is_shown)
            && page.read(cx).has_something_open()
        {
            page.read(cx).dismiss();
            return true;
        }
        !self.is_composer_folded(pane, window) && self.clear_reply_to(window, cx)
    }

    fn step_back_from_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_covered(cx)
            || self.shows_trouble
            || matches!(
                self.hub.read(cx).status,
                Status::Refused(_) | Status::Suspended | Status::TooOld
            )
            || self.at.page().is_none()
        {
            return false;
        }
        if self.fields.cancel_focused_input(window, cx) {
            self.focus_main(window, cx);
            cx.notify();
            return true;
        }
        match self.at.parent_in_settings(&self.hub.read(cx).index) {
            Some(parent) => self.go(parent, window, cx),
            None => self.leave_settings(window, cx),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    struct Keyboard {
        escape: EscapeKey,
        now: Instant,
    }

    impl Keyboard {
        fn new() -> Self {
            Self {
                escape: EscapeKey::default(),
                now: Instant::now(),
            }
        }

        fn press(&mut self, after_ms: u64) -> bool {
            self.now += Duration::from_millis(after_ms);
            self.escape.is_a_new_press(self.now)
        }

        fn release(&mut self, after_ms: u64) {
            self.now += Duration::from_millis(after_ms);
            self.escape.release(self.now);
        }
    }

    #[test]
    fn pressing_twice_counts_twice_however_quickly() {
        let mut keys = Keyboard::new();
        assert!(keys.press(0));
        keys.release(50);
        assert!(keys.press(60));
        keys.release(50);
        assert!(keys.press(2000));
    }

    #[test]
    fn holding_it_down_counts_once() {
        let mut keys = Keyboard::new();
        assert!(keys.press(0));
        assert!(!keys.press(1000), "the slowest first repeat");
        assert!((0..50).all(|_| !keys.press(30)));
        keys.release(30);
        assert!(keys.press(100));
    }

    #[test]
    fn holding_it_down_counts_once_where_every_repeat_is_a_release_and_a_press() {
        let mut keys = Keyboard::new();
        assert!(keys.press(0));
        for after in [500, 30, 30, 30] {
            keys.release(after);
            assert!(!keys.press(1));
        }
        keys.release(30);
        assert!(keys.press(100));
    }

    #[test]
    fn a_release_that_went_elsewhere_doesnt_block_it_for_long() {
        let mut keys = Keyboard::new();
        assert!(keys.press(0));
        assert!(keys.press(1300));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn escape_steps_up_through_settings_and_returns_to_threads() {
        use crate::{
            linux::mock_shell::{draws, runs_in_a_window},
            shell::At,
        };
        use meh_client::sidebar::Page;

        const NAME: &str =
            "escape_key::tests::escape_steps_up_through_settings_and_returns_to_threads";
        runs_in_a_window(NAME, Default::default(), async |shell, window, cx| {
            let press_escape = async |cx: &mut AsyncApp| {
                let keystroke = Keystroke::parse("escape").unwrap();
                let past = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
                shell.update(cx, |shell, _| shell.escape.release(past));
                window
                    .update(cx, |_, window, cx| {
                        window.dispatch_event(
                            PlatformInput::KeyDown(KeyDownEvent {
                                keystroke: keystroke.clone(),
                                is_held: false,
                                prefer_character_input: false,
                            }),
                            cx,
                        );
                        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
                    })
                    .unwrap();
                draws(2, window, cx).await;
            };

            let (thread, device, project) = shell.read_with(cx, |shell, cx| {
                let state = &shell.hub.read(cx).index.state;
                let thread = shell.at.thread().expect("starts on a thread");
                let device = *state.devices.keys().next().expect("mock has a device");
                let project = *state
                    .projects
                    .iter()
                    .find(|(_, project)| !project.is_for_chats)
                    .map(|(id, _)| id)
                    .expect("mock has a project");
                (thread, device, project)
            });

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        shell.go(At::Settings(Page::General), window, cx);
                        shell.go(At::Credits, window, cx);
                        shell.go(At::Licenses, window, cx);
                    });
                })
                .unwrap();
            draws(2, window, cx).await;
            assert_eq!(shell.read_with(cx, |shell, _| shell.at), At::Licenses);

            let licenses_search = window
                .update(cx, |_, window, cx| {
                    let search = shell
                        .read(cx)
                        .fields
                        .licenses
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .search_field();
                    search.update(cx, |input, cx| input.set_value("serde", window, cx));
                    search
                })
                .unwrap();
            draws(2, window, cx).await;
            assert_eq!(
                licenses_search.read_with(cx, |input, _| input.value()),
                "serde"
            );

            press_escape(cx).await;
            assert_eq!(
                shell.read_with(cx, |shell, _| shell.at),
                At::Licenses,
                "Esc clears a non-empty Settings search field before stepping up"
            );
            assert_eq!(licenses_search.read_with(cx, |input, _| input.value()), "");

            press_escape(cx).await;
            assert_eq!(
                shell.read_with(cx, |shell, _| shell.at),
                At::Credits,
                "Esc steps up from Licenses once its search field is empty"
            );

            press_escape(cx).await;
            assert_eq!(
                shell.read_with(cx, |shell, _| shell.at),
                At::Settings(Page::General),
                "Esc steps up from Credits to General"
            );

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| shell.show_keys(window, cx));
                })
                .unwrap();
            draws(2, window, cx).await;
            assert!(shell.read_with(cx, |shell, _| shell.over.is_some()));

            press_escape(cx).await;
            assert!(
                shell.read_with(cx, |shell, _| shell.over.is_none()),
                "Esc closes an open overlay before leaving Settings"
            );
            assert_eq!(
                shell.read_with(cx, |shell, _| shell.at),
                At::Settings(Page::General)
            );

            let pending_device = meh_proto::id::DeviceId::made_at(99);
            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        shell.hub.update(cx, |hub, _| {
                            let waiting = meh_link::api::members::Waiting {
                                device: pending_device,
                                name: "Phone".into(),
                                since_ms: 0,
                                typed_wrong: 0,
                            };
                            hub.board.index.beneath(|index| index.waiting.push(waiting));
                            hub.approving = Some(pending_device);
                        });
                        shell.follow_the_door(window, cx);
                    });
                })
                .unwrap();
            draws(2, window, cx).await;
            assert!(shell.read_with(cx, |shell, _| shell.letting_in.is_some()));

            press_escape(cx).await;
            assert!(
                shell.read_with(cx, |shell, _| shell.letting_in.is_none()),
                "Esc dismisses an open pairing code box before leaving Settings"
            );
            assert_eq!(
                shell.read_with(cx, |shell, _| shell.at),
                At::Settings(Page::General)
            );

            press_escape(cx).await;
            assert_eq!(
                shell.read_with(cx, |shell, _| shell.at),
                At::Thread(thread),
                "Esc from top-level Settings returns to threads"
            );

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        shell.go(At::Settings(Page::Projects), window, cx);
                        shell.go(At::Project(project), window, cx);
                    });
                })
                .unwrap();
            draws(2, window, cx).await;
            let (script_field, original_script) = window
                .update(cx, |_, window, cx| {
                    let field = shell
                        .read(cx)
                        .fields
                        .held_field("script")
                        .expect("project page renders setup script field");
                    let original = field.read(cx).value();
                    field.update(cx, |input, cx| {
                        input.focus(window, cx);
                        input.set_value("unsaved edit", window, cx);
                    });
                    (field, original)
                })
                .unwrap();
            draws(2, window, cx).await;

            press_escape(cx).await;
            assert_eq!(
                shell.read_with(cx, |shell, _| shell.at),
                At::Project(project),
                "Esc cancels a focused Settings field before stepping up"
            );
            assert_eq!(
                script_field.read_with(cx, |input, _| input.value()),
                original_script
            );

            press_escape(cx).await;
            assert_eq!(
                shell.read_with(cx, |shell, _| shell.at),
                At::Settings(Page::Projects)
            );

            press_escape(cx).await;
            assert_eq!(shell.read_with(cx, |shell, _| shell.at), At::Thread(thread));

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        shell.go(At::Settings(Page::Devices), window, cx);
                        shell.go(At::Device(device), window, cx);
                        shell.go(At::ThreadsOn(device), window, cx);
                    });
                })
                .unwrap();
            draws(2, window, cx).await;

            press_escape(cx).await;
            assert_eq!(shell.read_with(cx, |shell, _| shell.at), At::Device(device));

            press_escape(cx).await;
            assert_eq!(
                shell.read_with(cx, |shell, _| shell.at),
                At::Settings(Page::Devices)
            );

            press_escape(cx).await;
            assert_eq!(shell.read_with(cx, |shell, _| shell.at), At::Thread(thread));

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        shell.go(At::Settings(Page::General), window, cx);
                        shell.hub.update(cx, |hub, _| {
                            hub.status = Status::Offline("unreachable".into());
                        });
                        shell.show_trouble(window, cx);
                    });
                })
                .unwrap();
            draws(2, window, cx).await;
            assert!(shell.read_with(cx, |shell, _| shell.shows_trouble));

            press_escape(cx).await;
            assert_eq!(
                shell.read_with(cx, |shell, _| (shell.at, shell.shows_trouble)),
                (At::Settings(Page::General), true),
                "Esc does not leave Settings while the trouble screen covers it"
            );
        });
    }
}
