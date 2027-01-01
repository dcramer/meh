use super::{KeySource, PageKey, keystroke, resolve};
use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::{Overlay, then},
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::html_page::PageAction;
use meh_client::tabs::Pane;
use meh_client_mock::Scenario;
use meh_link::api::members::Waiting;
use meh_proto::id::{DeviceId, ThreadId};
use std::{cell::Cell, prelude::v1::test, rc::Rc};

const DIALOG: &str = "page_keys::tests::a_page_cannot_answer_a_dialog";
const DOOR: &str = "page_keys::tests::a_page_gets_nothing_done_while_a_device_is_let_in";
const STOPS: &str = "page_keys::tests::an_extension_cannot_stop_an_agent";
const OTHER_THREAD: &str = "page_keys::tests::an_edit_is_only_for_the_thread_it_was_for";
const KEYBOARD: &str = "page_keys::tests::a_key_that_does_nothing_leaves_the_keyboard";
const PRESS: &str = "page_keys::tests::only_a_press_beside_what_is_open_closes_it";
const PAGE_FOCUS: &str = "page_keys::tests::pressing_a_page_blurs_the_composer";
const TALK: &str = "page_keys::tests::a_page_can_stop_you_talking_but_not_start_it";
const FORWARDED_ENTER: &str =
    "page_keys::tests::forwarded_enter_does_not_replace_selected_text_with_newline";
const COMPOSER: &str =
    "page_keys::tests::a_page_gets_only_shortcuts_through_and_you_can_still_type";

fn pressed_in_an_extension(key: &str, ctrl: bool) -> PageAction {
    PageAction::KeyDown {
        key: key.into(),
        ctrl,
        meta: false,
        alt: false,
        shift: false,
    }
}

struct Its {
    shell: Entity<Shell>,
    window: AnyWindowHandle,
}

impl Its {
    fn does<T>(
        &self,
        cx: &mut AsyncApp,
        does: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> T,
    ) -> T {
        let shell = self.shell.clone();
        let done = self.window.update(cx, |_, window, cx| {
            shell.update(cx, |shell, cx| does(shell, window, cx))
        });
        done.unwrap()
    }

    async fn extension_sends(&self, action: PageAction, cx: &mut AsyncApp) {
        self.does(cx, |shell, window, cx| {
            shell.handle_page_action(WeakEntity::new_invalid(), &action, window, cx);
        });
        draws(3, self.window, cx).await;
    }

    async fn conversation_sends(&self, key: &str, ctrl: bool, cx: &mut AsyncApp) {
        let held = Modifiers {
            control: ctrl,
            ..Modifiers::default()
        };
        self.does(cx, |shell, window, cx| {
            let At::Thread(thread) = shell.at else {
                panic!("a thread is open");
            };
            let source = KeySource::Conversation(thread);
            shell.key_from_page(source, key, held, window, cx);
        });
        draws(3, self.window, cx).await;
    }

    async fn someone_presses(&self, key: &'static str, cx: &mut AsyncApp) {
        let pressed = Keystroke::parse(key).unwrap();
        let does = |_: AnyView, window: &mut Window, cx: &mut App| {
            window.dispatch_keystroke(pressed, cx);
        };
        self.window.update(cx, does).unwrap();
        draws(1, self.window, cx).await;
    }

    async fn asks(&self, cx: &mut AsyncApp) -> Rc<Cell<bool>> {
        let agreed = Rc::new(Cell::new(false));
        let agrees = agreed.clone();
        self.does(cx, |shell, window, cx| {
            let run = then(move |_, _, _| agrees.set(true));
            shell.confirm("Add it?", "It can do a lot.", "Add", run, window, cx);
        });
        draws(2, self.window, cx).await;
        agreed
    }

    fn is_in_the_composer(&self, cx: &mut AsyncApp) -> bool {
        self.does(cx, |shell, window, cx| {
            shell.composer.is_focused(window, cx)
        })
    }

    fn is_asking(&self, cx: &mut AsyncApp) -> bool {
        self.does(cx, |shell, _, _| shell.over.is_some())
    }

    fn typed(&self, cx: &mut AsyncApp) -> String {
        self.does(cx, |shell, _, cx| shell.composer.value(cx).to_string())
    }
}

#[test]
fn a_page_cannot_answer_a_dialog() {
    runs_in_a_window(DIALOG, Scenario::default(), async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
        let agreed = its.asks(cx).await;
        for (key, ctrl) in [
            ("Enter", false),
            (" ", false),
            ("Escape", false),
            ("k", true),
        ] {
            its.extension_sends(pressed_in_an_extension(key, ctrl), cx)
                .await;
            its.conversation_sends(key, ctrl, cx).await;
            assert!(!agreed.get(), "{key} agreed");
            assert!(its.is_asking(cx), "{key} closed it");
        }
        its.someone_presses("enter", cx).await;
        assert!(agreed.get() && !its.is_asking(cx));

        its.does(cx, |shell, window, cx| {
            let sent = pressed_in_an_extension("k", true);
            shell.handle_page_action(WeakEntity::new_invalid(), &sent, window, cx);
            shell.confirm("Add it?", "", "Add", then(|_, _, _| {}), window, cx);
        });
        draws(3, window, cx).await;
        let is_the_dialog = its.does(cx, |shell, _, _| {
            matches!(shell.over, Some(Overlay::Dialog(_)))
        });
        assert!(is_the_dialog, "a key from just before replaced it");
    });
}

#[test]
fn a_page_gets_only_shortcuts_through_and_you_can_still_type() {
    runs_in_a_window(COMPOSER, Scenario::default(), async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
        for key in ["h", "i", " ", "/", "x", "Backspace"] {
            its.conversation_sends(key, false, cx).await;
        }
        assert_eq!(its.typed(cx), "hi /");
        for (key, ctrl) in [
            ("x", false),
            ("Enter", false),
            ("Enter", true),
            ("Backspace", false),
        ] {
            its.extension_sends(pressed_in_an_extension(key, ctrl), cx)
                .await;
        }
        assert_eq!(its.typed(cx), "hi /");
        its.extension_sends(pressed_in_an_extension("Escape", false), cx)
            .await;
        its.extension_sends(pressed_in_an_extension("k", true), cx)
            .await;
        assert!(its.is_asking(cx), "Ctrl+K didn't come through");
    });
}

#[test]
fn what_the_conversation_doesnt_need_is_for_its_composer() {
    let thread = ThreadId::made_at(1);
    let its = |key, control, shift| {
        let held = Modifiers {
            control,
            shift,
            ..Modifiers::default()
        };
        let pressed = keystroke(key, held);
        let from = |source| resolve(source, pressed.clone());
        (
            from(KeySource::Conversation(thread)),
            from(KeySource::ExtensionPage),
        )
    };
    for (key, control, shift) in [
        ("Tab", false, false),
        ("Tab", false, true),
        ("e", true, false),
        ("h", true, false),
        ("E", true, true),
        ("F5", false, false),
        ("Enter", false, false),
    ] {
        let (ours, extensions) = its(key, control, shift);
        assert!(
            matches!(ours, Some(PageKey::Edit(its, _)) if its == thread),
            "{key}"
        );
        assert!(extensions.is_none(), "{key}");
    }
}

#[test]
fn an_edit_is_only_for_the_thread_it_was_for() {
    runs_in_a_window(
        OTHER_THREAD,
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            draws(2, window, cx).await;
            its.does(cx, |shell, window, cx| {
                let another = KeySource::Conversation(ThreadId::made_at(1));
                shell.key_from_page(another, "a", Modifiers::default(), window, cx);
            });
            draws(3, window, cx).await;
            assert_eq!(its.typed(cx), "");
            its.does(cx, |shell, window, cx| {
                let At::Thread(thread) = shell.at else {
                    panic!("a thread is open");
                };
                let source = KeySource::Conversation(thread);
                shell.key_from_page(source, "a", Modifiers::default(), window, cx);
                shell.go(At::New(None), window, cx);
            });
            draws(3, window, cx).await;
            assert_eq!(its.typed(cx), "");
        },
    );
}

#[test]
fn an_extension_cannot_stop_an_agent() {
    runs_in_a_window(STOPS, Scenario::default(), async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
        let running = its.does(cx, |shell, _, cx| {
            let threads = &shell.hub.read(cx).index.threads;
            let mut running = threads.iter().filter(|(_, its)| its.status.can_stop);
            running.next().map(|(thread, _)| *thread)
        });
        let thread = running.expect("an agent runs");
        its.does(cx, |shell, window, cx| {
            shell.go(At::Thread(thread), window, cx);
        });
        draws(3, window, cx).await;
        let asks =
            |cx: &mut AsyncApp| its.does(cx, |shell, _, _| shell.escape.asks_to_stop(thread));
        for _ in 0..2 {
            its.extension_sends(pressed_in_an_extension("Escape", false), cx)
                .await;
            its.extension_sends(PageAction::KeyUp("Escape".into()), cx)
                .await;
            assert!(!asks(cx));
        }
        its.conversation_sends("Escape", false, cx).await;
        assert!(asks(cx), "the conversation still asks");
    });
}

#[test]
fn a_page_gets_nothing_done_while_a_device_is_let_in() {
    runs_in_a_window(DOOR, Scenario::default(), async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
        let device = DeviceId::made_at(1);
        its.does(cx, |shell, window, cx| {
            shell.hub.update(cx, |hub, _| {
                let waiting = Waiting {
                    device,
                    name: "A laptop".into(),
                    since_ms: 0,
                    typed_wrong: 0,
                };
                let index = &mut hub.board.index;
                index.beneath(|index| index.waiting.push(waiting));
                hub.approving = Some(device);
            });
            shell.follow_the_door(window, cx);
            assert!(shell.letting_in.is_some());
        });
        draws(2, window, cx).await;
        its.conversation_sends("1", false, cx).await;
        assert_eq!(its.typed(cx), "");
        its.extension_sends(pressed_in_an_extension("k", true), cx)
            .await;
        assert!(!its.is_asking(cx), "Ctrl+K came through");
    });
}

#[test]
fn a_key_that_does_nothing_leaves_the_keyboard() {
    runs_in_a_window(KEYBOARD, Scenario::default(), async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            shell.list_focus.focus(window, cx);
        });
        assert!(!its.is_in_the_composer(cx));
        its.does(cx, |shell, window, cx| {
            let another = KeySource::Conversation(ThreadId::made_at(1));
            shell.key_from_page(another, "a", Modifiers::default(), window, cx);
        });
        draws(3, window, cx).await;
        assert!(!its.is_in_the_composer(cx), "an edit for another thread");
        its.extension_sends(pressed_in_an_extension("w", true), cx)
            .await;
        assert!(!its.is_in_the_composer(cx), "closing no tab");
        its.conversation_sends("a", false, cx).await;
        assert!(its.is_in_the_composer(cx));
        assert_eq!(its.typed(cx), "a");
    });
}

#[test]
fn pressing_a_page_blurs_the_composer() {
    runs_in_a_window(
        PAGE_FOCUS,
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            draws(2, window, cx).await;
            assert!(its.is_in_the_composer(cx));

            its.does(cx, |shell, window, cx| shell.a_page_was_pressed(window, cx));
            draws(2, window, cx).await;
            assert!(
                !its.is_in_the_composer(cx),
                "clicking inside the conversation page must blur the composer"
            );

            its.conversation_sends("a", false, cx).await;
            assert!(its.is_in_the_composer(cx));
            assert_eq!(its.typed(cx), "a");

            its.extension_sends(PageAction::PointerDown, cx).await;
            assert!(!its.is_in_the_composer(cx));

            its.asks(cx).await;
            its.extension_sends(PageAction::PointerDown, cx).await;
            assert!(its.is_asking(cx));
            assert!(its.does(cx, |shell, window, _| shell.list_focus.is_focused(window)));
        },
    );
}

#[test]
fn only_a_press_beside_what_is_open_closes_it() {
    runs_in_a_window(PRESS, Scenario::default(), async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
        its.extension_sends(pressed_in_an_extension("k", true), cx)
            .await;
        assert!(its.is_asking(cx));
        its.extension_sends(PageAction::PointerDown, cx).await;
        assert!(its.is_asking(cx), "the extension's page closed it");
        its.extension_sends(PageAction::CoverPressed, cx).await;
        assert!(!its.is_asking(cx));
    });
}

#[test]
fn a_page_can_stop_you_talking_but_not_start_it() {
    runs_in_a_window(TALK, Scenario::default(), async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
        let holds = |cx: &mut AsyncApp| its.does(cx, |shell, _, _| shell.talk_key.is_down);
        its.extension_sends(pressed_in_an_extension("i", true), cx)
            .await;
        assert!(!holds(cx));
        for released in ["i", "Control"] {
            its.does(cx, Shell::talk_key_pressed);
            assert!(holds(cx));
            its.extension_sends(PageAction::KeyUp("Escape".into()), cx)
                .await;
            assert!(holds(cx));
            its.extension_sends(PageAction::KeyUp(released.into()), cx)
                .await;
            until(cx, "the release", |cx| {
                (!its.shell.read(cx).talk_key.is_down).then_some(())
            })
            .await;
        }
    });
}

#[test]
fn forwarded_enter_does_not_replace_selected_text_with_newline() {
    use meh_proto::content::texts;

    runs_in_a_window(
        FORWARDED_ENTER,
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            draws(2, window, cx).await;
            let thread = its.does(cx, |shell, window, cx| {
                let At::Thread(thread) = shell.at else {
                    panic!("a thread is open");
                };
                shell.composer.field_for_test().update(cx, |field, cx| {
                    field.set_value("Here's the clay.".to_owned(), window, cx);
                    field.set_selected_range(0.."Here's the clay.".len(), cx);
                });
                shell.composer_changed(Pane::Main, cx);
                shell.composer.focus(window, cx);
                thread
            });
            draws(1, window, cx).await;
            its.conversation_sends("Enter", false, cx).await;
            its.does(cx, |shell, _, cx| {
                let board = &shell.hub.read(cx).board;
                let rows = board.unsent(thread);
                assert_eq!(
                    rows.len(),
                    1,
                    "selected text should submit instead of becoming \\n; field={:?}",
                    shell.composer.value(cx)
                );
                let unsent = board.outbox().get(rows[0].id).unwrap();
                assert_eq!(
                    texts(&unsent.content).collect::<Vec<_>>(),
                    vec!["Here's the clay."]
                );
                assert_eq!(shell.composer.value(cx).as_str(), "");
            });
            its.conversation_sends("لا", false, cx).await;
            assert_eq!(its.typed(cx), "لا");
        },
    );
}
