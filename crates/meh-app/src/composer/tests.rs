use super::*;
use std::prelude::v1::test;

#[test]
fn held_enter_stays_blocked_after_prompt_handoff_and_on_dialog() {
    let mut guard = PromptEnterGuard::default();
    let t0 = Instant::now();
    guard.arm(t0);
    assert!(guard.blocks_action(t0 + Duration::from_millis(50), true));
    assert!(guard.blocks_action(t0 + Duration::from_millis(450), true));
    assert!(guard.blocks_action(t0 + Duration::from_millis(900), true));
    assert!(guard.blocks_action(t0 + Duration::from_millis(1800), true));

    guard.release_enter(t0 + Duration::from_millis(1850));
    assert!(guard.blocks_action(t0 + Duration::from_millis(1860), true));
    guard.release_enter(t0 + Duration::from_millis(1900));
    assert!(!guard.blocks_action(t0 + Duration::from_millis(1960), true));

    assert!(guard.blocks_action(t0 + Duration::from_millis(2000), true));
    guard.release_enter(t0 + Duration::from_millis(2050));
    assert!(!guard.blocks_action(t0 + Duration::from_millis(2150), true));
}

#[test]
fn non_enter_input_clears_handoff_cooldown_while_still_blocking_held_enter() {
    let mut guard = PromptEnterGuard::default();
    let t0 = Instant::now();
    guard.arm(t0);
    guard.on_non_enter();
    assert!(!guard.blocks_action(t0 + Duration::from_millis(20), true));
    assert!(guard.blocks_action(t0 + Duration::from_millis(50), true));
    guard.mark_held(t0 + Duration::from_millis(80));
    assert!(guard.blocks_action(t0 + Duration::from_millis(100), true));
}

#[test]
fn a_click_keeps_a_held_enter_blocked() {
    let mut guard = PromptEnterGuard::default();
    let t0 = Instant::now();
    guard.arm(t0);
    assert!(guard.blocks_action(t0 + Duration::from_millis(900), true));
    guard.on_mouse_down();
    assert!(guard.blocks_action(t0 + Duration::from_millis(930), true));
    guard.release_enter(t0 + Duration::from_millis(950));
    assert!(!guard.blocks_action(t0 + Duration::from_millis(1050), true));
}

#[test]
fn a_new_enter_counts_after_a_click() {
    let mut guard = PromptEnterGuard::default();
    let t0 = Instant::now();
    guard.arm(t0);
    guard.on_mouse_down();
    assert!(!guard.blocks_action(t0 + Duration::from_millis(300), true));
}

#[test]
fn thread_composer_enter_outside_prompt_context_is_not_blocked() {
    let mut guard = PromptEnterGuard::default();
    let t0 = Instant::now();
    assert!(!guard.blocks_action(t0, false));
    assert!(!guard.blocks_action(t0 + Duration::from_millis(20), false));
}

#[test]
fn modified_enter_is_not_treated_as_plain_enter() {
    assert!(is_plain_enter(&Keystroke::parse("enter").unwrap()));
    assert!(!is_plain_enter(&Keystroke::parse("shift-enter").unwrap()));
    assert!(!is_plain_enter(&Keystroke::parse("ctrl-enter").unwrap()));
    assert!(!is_plain_enter(&Keystroke::parse("cmd-enter").unwrap()));
}

#[cfg(target_os = "linux")]
#[test]
fn composer_sync_and_send_guards() {
    use crate::linux::mock_shell::{draws, runs_in_a_window};
    use meh_client::drafts::Brings;
    use meh_client_mock::Scenario;
    use meh_proto::content::texts;

    const NAME: &str = "composer::tests::composer_sync_and_send_guards";
    runs_in_a_window(NAME, Scenario::default(), async |shell, window, cx| {
        draws(2, window, cx).await;
        let thread = window
            .update(cx, |_, _, cx| match shell.read(cx).at {
                At::Thread(thread) => thread,
                _ => panic!("expected an open thread"),
            })
            .unwrap();
        let of = Of::Thread(thread);

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.hub.update(cx, |hub, _| {
                        let keeper = hub.board.drafts().keeper();
                        let kept = keeper
                            .keep(
                                "clay.png",
                                Brings::Bytes(b"\x89PNG\r\n\x1a\n".to_vec()),
                                meh_client::now_ms(),
                            )
                            .unwrap();
                        hub.board.attaches(&of, kept);
                        hub.board.types(&of, "Here's the clay.");
                    });
                    assert_eq!(shell.composer.value(cx).as_str(), "");
                    assert_eq!(shell.composer.input.shown(), "");

                    shell.send(window, cx);
                    assert!(
                        shell
                            .hub
                            .read(cx)
                            .board
                            .outbox()
                            .on_their_way(thread)
                            .is_empty(),
                        "stale empty editor must not send attachments without draft text"
                    );
                    assert_eq!(shell.composer.value(cx).as_str(), "Here's the clay.");

                    shell.send(window, cx);
                    let ids = shell.hub.read(cx).board.outbox().on_their_way(thread);
                    assert_eq!(ids.len(), 1);
                    let unsent = shell.hub.read(cx).board.outbox().get(ids[0]).unwrap();
                    assert_eq!(
                        texts(&unsent.content).collect::<Vec<_>>(),
                        vec!["Here's the clay."]
                    );
                    assert_eq!(shell.composer.value(cx).as_str(), "");
                });
            })
            .unwrap();
        draws(2, window, cx).await;

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.composer.field_for_test().update(cx, |field, cx| {
                        field.replace_and_mark_text_in_range(None, "ni", None, window, cx);
                        assert!(field.is_composing());
                    });
                    let before = shell.hub.read(cx).board.outbox().on_their_way(thread).len();
                    let generation = shell.hub.read(cx).draft_generation(&of);
                    let other = cx.weak_entity();
                    shell.speech(cx).update(cx, |speech, _| {
                        speech.set_talker_for_test(other, of.clone(), generation);
                    });
                    shell.send(window, cx);
                    assert_eq!(
                        shell.hub.read(cx).board.outbox().on_their_way(thread).len(),
                        before,
                        "composing IME text must not be sent"
                    );
                    assert!(
                        shell.toasts.is_empty(),
                        "composing IME text must return before speech or attachment warnings"
                    );
                    shell.speech(cx).update(cx, |speech, _| {
                        speech.set_talker_for_test(
                            WeakEntity::new_invalid(),
                            of.clone(),
                            generation,
                        );
                    });
                    shell.hub.update(cx, |hub, cx| {
                        hub.types(&of, "Returned while composing", cx);
                    });
                    shell.follow_draft(window, cx);
                    assert_eq!(shell.composer.value(cx).as_str(), "ni");

                    shell.composer.field_for_test().update(cx, |field, cx| {
                        field.replace_and_mark_text_in_range(None, "", None, window, cx);
                        assert!(!field.is_composing());
                    });
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, _, cx| {
                assert_eq!(
                    shell.read(cx).composer.value(cx).as_str(),
                    "Returned while composing"
                );
            })
            .unwrap();

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let generation = shell.hub.read(cx).draft_generation(&of);
                    let other = cx.weak_entity();
                    shell.speech(cx).update(cx, |speech, _| {
                        speech.set_talker_for_test(other, of.clone(), generation);
                    });
                    let before = shell.hub.read(cx).board.outbox().on_their_way(thread).len();
                    shell.send(window, cx);
                    assert_eq!(
                        shell.hub.read(cx).board.outbox().on_their_way(thread).len(),
                        before,
                        "send must wait while another window is dictating into this draft"
                    );
                    shell.speech(cx).update(cx, |speech, _| {
                        speech.set_talker_for_test(
                            WeakEntity::new_invalid(),
                            of.clone(),
                            generation,
                        );
                    });
                });
            })
            .unwrap();

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let new_gen = shell.hub.read(cx).draft_generation(&Of::New);
                    let other = cx.weak_entity();
                    shell.speech(cx).update(cx, |speech, _| {
                        speech.set_talker_for_test(other, Of::New, new_gen);
                    });
                    assert!(shell.speech(cx).read(cx).is_talking_in(&Of::New, new_gen));
                    shell.open_prompt("Replacement prompt".into(), None, None, window, cx);
                    let next_gen = shell.hub.read(cx).draft_generation(&Of::New);
                    assert_ne!(next_gen, new_gen);
                    assert!(
                        !shell.speech(cx).read(cx).is_talking_in(&Of::New, next_gen),
                        "replacing the prompt must invalidate an older dictation generation"
                    );
                });
            })
            .unwrap();

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let missing = ThreadId::made_at(9_999);
                    assert!(!shell.says_from_a_screen(
                        missing,
                        &["button".into()],
                        "Fix this",
                        window,
                        cx,
                    ));
                });
            })
            .unwrap();
    });
}
