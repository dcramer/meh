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
    use meh_client::{drafts::Brings, tabs::Pane};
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

                    shell.send(Pane::Main, window, cx);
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

                    shell.send(Pane::Main, window, cx);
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
                    shell.send(Pane::Main, window, cx);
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
                    shell.follow_draft(Pane::Main, window, cx);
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
                    shell.send(Pane::Main, window, cx);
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

#[cfg(target_os = "linux")]
#[test]
fn pending_attachments_show_while_loading_and_can_be_cancelled() {
    use crate::linux::mock_shell::{draws, runs_in_a_window};
    use meh_client_mock::Scenario;
    use std::sync::mpsc;

    const NAME: &str =
        "composer::tests::pending_attachments_show_while_loading_and_can_be_cancelled";
    runs_in_a_window(NAME, Scenario::default(), async |shell, window, cx| {
        draws(2, window, cx).await;
        let thread = window
            .update(cx, |_, _, cx| match shell.read(cx).at {
                At::Thread(thread) => thread,
                _ => panic!("expected an open thread"),
            })
            .unwrap();
        let of = Of::Thread(thread);
        let (release_first_tx, release_first_rx) = mpsc::channel::<()>();
        let (release_second_tx, release_second_rx) = mpsc::channel::<()>();

        let (first_id, second_id) = window
            .update(cx, |_, _, cx| {
                shell.update(cx, |shell, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        type Read = Box<dyn FnOnce() -> Result<(String, Vec<u8>), String> + Send>;
                        let reads: Vec<(String, Read)> = vec![
                            (
                                "photo.jpg".into(),
                                Box::new(move || {
                                    let _ = release_first_rx.recv();
                                    Ok(("photo.jpg".into(), b"\xff\xd8\xff".to_vec()))
                                }),
                            ),
                            (
                                "notes.md".into(),
                                Box::new(move || {
                                    let _ = release_second_rx.recv();
                                    Ok(("notes.md".into(), b"# Notes".to_vec()))
                                }),
                            ),
                        ];
                        hub.attach(of.clone(), reads, cx);
                        let pending = hub.pending_attachments(&of);
                        assert_eq!(pending.len(), 2);
                        assert_eq!(pending[0].name, "photo.jpg");
                        assert!(pending[0].is_picture);
                        assert_eq!(pending[1].name, "notes.md");
                        assert!(!pending[1].is_picture);
                        assert!(hub.is_arriving(&of));
                        (pending[0].id, pending[1].id)
                    })
                })
            })
            .unwrap();

        draws(2, window, cx).await;

        window
            .update(cx, |_, _, cx| {
                shell.update(cx, |shell, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        hub.cancel_pending_attachment(&of, first_id, cx);
                        let pending = hub.pending_attachments(&of);
                        assert_eq!(pending.len(), 1);
                        assert_eq!(pending[0].id, second_id);
                    });
                });
            })
            .unwrap();

        let _ = release_first_tx.send(());
        let _ = release_second_tx.send(());

        for _ in 0..40 {
            draws(1, window, cx).await;
            let done = window
                .update(cx, |_, _, cx| !shell.read(cx).hub.read(cx).is_arriving(&of))
                .unwrap();
            if done {
                break;
            }
        }

        window
            .update(cx, |_, _, cx| {
                let hub = shell.read(cx).hub.read(cx);
                assert!(!hub.is_arriving(&of));
                assert!(hub.pending_attachments(&of).is_empty());
                let attached = hub.drafts().attached(&of);
                assert_eq!(attached.len(), 1);
                assert_eq!(attached[0].name, "notes.md");
            })
            .unwrap();
    });
}

#[cfg(target_os = "linux")]
#[test]
fn ambient_reply_layout_escape_and_explicit_artifact() {
    use crate::{
        linux::mock_shell::{draws, runs_in_a_window, until},
        overlays::Overlay,
    };
    use meh_client::{
        cards::CardId,
        tabs::{Key, Pane, SpacePanel, Tab},
    };
    use meh_client_mock::Scenario;
    use meh_proto::{
        artifact::{ArtifactKind, ArtifactSummary},
        cards::Kind as CardKind,
        event::{ReplyTarget, ReplyTo},
        id::ArtifactId,
    };

    const NAME: &str = "composer::tests::ambient_reply_layout_escape_and_explicit_artifact";
    runs_in_a_window(NAME, Scenario::Spaces, async |shell, window, cx| {
        draws(2, window, cx).await;

        let home_thread = until(cx, "Home space thread", |cx| {
            shell
                .read(cx)
                .hub
                .read(cx)
                .index
                .spaces
                .values()
                .find(|space| space.name == "Home")
                .map(|space| space.thread_id)
        })
        .await;
        let art_id = ArtifactId::made_at(77);
        let summary = ArtifactSummary {
            id: art_id,
            kind: ArtifactKind::Widget,
            name: "City Map".to_owned(),
            icon: Some("map".to_owned()),
            owner: home_thread,
            owner_device: None,
            ownership_generation: 0,
            latest_version: 1,
            state_rev: 0,
            state_schema_version: 1,
            has_errors: false,
            is_sandboxed: true,
            created_at_ms: 1_000,
            updated_at_ms: 1_000,
            archived_at_ms: None,
        };

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        hub.board.index.beneath(|index| {
                            index.artifacts.insert(art_id, summary.clone());
                        });
                        cx.notify();
                    });
                    shell.go(At::Thread(home_thread), window, cx);
                    if !shell.is_sidebar_hidden(window) {
                        shell.turn_sidebar(window, cx);
                    }
                    assert!(
                        !shell.is_narrow_workspace(window),
                        "collapsed sidebar must give a wide split workspace"
                    );
                });
            })
            .unwrap();
        draws(2, window, cx).await;

        let send_and_take_reply =
            |text: &str, window: AnyWindowHandle, cx: &mut AsyncApp| -> Option<ReplyTo> {
                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let before = shell
                                .hub
                                .read(cx)
                                .board
                                .outbox()
                                .on_their_way(home_thread)
                                .len();
                            shell.composer.field_for_test().update(cx, |field, cx| {
                                field.set_value(format!("quick: {text}"), window, cx);
                            });
                            shell.composer_changed(Pane::Main, cx);
                            shell.send(Pane::Main, window, cx);
                            let ids = shell.hub.read(cx).board.outbox().on_their_way(home_thread);
                            assert_eq!(ids.len(), before + 1, "expected '{text}' to enqueue");
                            shell
                                .hub
                                .read(cx)
                                .board
                                .outbox()
                                .get(*ids.last().unwrap())
                                .unwrap()
                                .reply_to
                                .clone()
                        })
                    })
                    .unwrap()
            };

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.open_tab_where(Tab::artifact(&summary), false, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                let s = shell.read(cx);
                assert!(s.is_right_pane_visible(window));
                assert!(!s.is_conversation_covered(window));
                assert!(s.raw_ambient_reply(Pane::Main, window, cx).is_none());
                assert!(s.reply_to(Pane::Main, window, cx).is_none());
            })
            .unwrap();
        assert_eq!(
            send_and_take_reply("chat beside split artifact", window, cx),
            None
        );

        let file_tab = Tab::file("readme.md", CardKind::Code, None);
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.open_tab_where(file_tab.clone(), false, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                let s = shell.read(cx);
                assert!(s.is_right_pane_visible(window));
                assert!(!s.is_conversation_covered(window));
                assert!(s.raw_ambient_reply(Pane::Main, window, cx).is_none());
                assert!(s.reply_to(Pane::Main, window, cx).is_none());
            })
            .unwrap();
        assert_eq!(
            send_and_take_reply("chat beside split file", window, cx),
            None
        );

        let mem_key = Key::Space(SpacePanel::Memory);
        let mem_card_id = CardId::new(home_thread, mem_key.clone());
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.open_space_document(SpacePanel::Memory, false, false, window, cx);
                });
            })
            .unwrap();
        until(cx, "Space Memory card loaded content", |cx| {
            shell
                .read(cx)
                .cards
                .get(&mem_card_id)
                .and_then(|card| card.ambient_reply(cx))
        })
        .await;
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                let s = shell.read(cx);
                assert!(s.is_right_pane_visible(window));
                assert!(!s.is_conversation_covered(window));
                assert!(s.raw_ambient_reply(Pane::Main, window, cx).is_none());
                assert!(s.reply_to(Pane::Main, window, cx).is_none());
            })
            .unwrap();
        assert_eq!(
            send_and_take_reply("chat beside space memory", window, cx),
            None
        );

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.turn_sidebar(window, cx);
                    assert!(shell.is_narrow_workspace(window));
                    shell.select_tab(&mem_key, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    assert!(shell.is_narrow_showing_panel(window));
                    assert!(shell.is_conversation_covered(window));
                    let ambient = shell
                        .active_ambient_reply(Pane::Main, window, cx)
                        .expect("narrow folded panel must provide ambient_reply");
                    assert!(ambient.is_open_only);
                    assert!(matches!(
                        &ambient.to,
                        ReplyTarget::File { path, .. } if path == "MEMORY.md"
                    ));

                    window.focus(&shell.focus, cx);
                    assert!(!shell.composer.is_focused(window, cx));
                    assert!(!shell.clear_reply_to(window, cx));
                    assert!(shell.active_ambient_reply(Pane::Main, window, cx).is_some());

                    shell.composer.focus(window, cx);
                    assert!(shell.composer.is_focused(window, cx));
                    shell.escape("test", window, cx);
                    assert!(shell.active_ambient_reply(Pane::Main, window, cx).is_none());
                    assert!(shell.reply_to(Pane::Main, window, cx).is_none());
                });
            })
            .unwrap();
        draws(2, window, cx).await;

        let art_key = Key::Artifact(art_id);
        let art_card_id = CardId::new(home_thread, art_key.clone());
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.turn_sidebar(window, cx);
                    shell.close_tab(&mem_key, window, cx);
                    shell.open_tab_where(Tab::artifact(&summary), true, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                let s = shell.read(cx);
                assert!(s.is_split_expanded());
                assert!(s.is_conversation_covered(window));
                assert_eq!(
                    s.active_ambient_reply(Pane::Main, window, cx),
                    Some(ReplyTo::open_artifact(art_id, "City Map".into()))
                );
                let card = s.cards.get(&art_card_id).expect("expanded artifact card");
                assert!(
                    !card.shows_header_ask_for_test(true, false, cx),
                    "expanded artifact must omit redundant Ask button while ambient is active"
                );
                assert!(
                    card.shows_header_ask_for_test(true, true, cx),
                    "expanded artifact must re-show Ask button after ambient is dismissed"
                );
            })
            .unwrap();
        assert_eq!(
            send_and_take_reply("question on expanded artifact", window, cx),
            Some(ReplyTo::open_artifact(art_id, "City Map".into()))
        );

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.composer.focus(window, cx);
                    shell
                        .escape
                        .release(Instant::now() - Duration::from_millis(50));
                    shell.escape("test", window, cx);
                    assert!(shell.active_ambient_reply(Pane::Main, window, cx).is_none());
                    assert!(shell.reply_to(Pane::Main, window, cx).is_none());
                });
            })
            .unwrap();
        assert_eq!(send_and_take_reply("after esc dismiss", window, cx), None);

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.close_tab(&art_key, window, cx);
                    shell.open_tab_where(Tab::artifact(&summary), true, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    assert!(shell.active_ambient_reply(Pane::Main, window, cx).is_some());
                    shell.set_explicit_reply(
                        home_thread,
                        ReplyTo::artifact(art_id, "City Map".into()),
                        None,
                        window,
                        cx,
                    );
                    shell
                        .escape
                        .release(Instant::now() - Duration::from_millis(50));
                    shell.escape("test", window, cx);
                    assert!(shell.explicit_reply_to(Pane::Main, cx).is_none());
                    assert!(
                        shell.active_ambient_reply(Pane::Main, window, cx).is_none(),
                        "clearing an explicit reply with Esc on a expanded card must also suppress ambient"
                    );
                });
            })
            .unwrap();

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.close_tab(&art_key, window, cx);
                    shell.open_tab_where(Tab::artifact(&summary), true, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let ambient = shell
                        .active_ambient_reply(Pane::Main, window, cx)
                        .expect("reopening the tab restores ambient_reply");
                    shell.suppress_ambient(
                        home_thread,
                        ambient_suppression_key(&ambient.to),
                        Some(art_key.clone()),
                    );
                    assert!(shell.active_ambient_reply(Pane::Main, window, cx).is_none());
                    let card = shell
                        .cards
                        .get(&art_card_id)
                        .expect("expanded artifact card after dismiss");
                    assert!(
                        card.shows_header_ask_for_test(true, true, cx),
                        "dismissing ambient context on expanded artifact re-enables Ask"
                    );
                    assert!(
                        card.trigger_header_ask_for_test(true, true, cx),
                        "clicking Ask on dismissed expanded artifact re-attaches reply"
                    );
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    assert_eq!(
                        shell.explicit_reply_to(Pane::Main, cx),
                        Some(ReplyTo::artifact(art_id, "City Map".into()))
                    );
                    assert!(shell.clear_reply_to(window, cx));
                    assert!(shell.active_ambient_reply(Pane::Main, window, cx).is_none());
                });
            })
            .unwrap();
        assert_eq!(send_and_take_reply("after x dismiss", window, cx), None);

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let before_transcript = shell.hub.read(cx).prefs.shows_transcript;
                    shell.toggle_conversation_view(window, cx);
                    assert_eq!(
                        shell.hub.read(cx).prefs.shows_transcript,
                        before_transcript,
                        "⌘⇧O must not toggle summary/transcript while an expanded tab covers the conversation"
                    );

                    shell.open_space_files(Some("shopping.md".into()), true, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let files_key = Key::Space(SpacePanel::Files);
                    let shopping_key = AmbientSuppressionKey::File("files/shopping.md".into());
                    shell.suppress_ambient(home_thread, shopping_key.clone(), Some(files_key.clone()));
                    assert!(shell.is_ambient_suppressed(
                        home_thread,
                        &meh_proto::event::ReplyTarget::File {
                            path: "files/shopping.md".into(),
                            name: "shopping.md".into(),
                        },
                    ));
                    shell.open_space_files(Some("other.md".into()), true, window, cx);
                    shell.close_tab(&files_key, window, cx);
                    assert!(
                        !shell.is_ambient_suppressed(
                            home_thread,
                            &meh_proto::event::ReplyTarget::File {
                                path: "files/shopping.md".into(),
                                name: "shopping.md".into(),
                            },
                        ),
                        "closing Space Files tab must clear previously suppressed file A even after switching to file B"
                    );
                });
            })
            .unwrap();

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.open_tab_where(Tab::artifact(&summary), true, window, cx);
                    shell.show_conversation(window, cx);
                    assert!(!shell.is_split_expanded());
                    assert!(shell.side.tabs.has_split_key(&art_key));
                    shell.open_artifact_from_tool(home_thread, art_id, window, cx);
                    assert!(
                        !shell.is_split_expanded(),
                        "open_artifact_from_tool must not yank user from conversation into an expanded tab"
                    );
                    shell.open_tab_where(Tab::artifact(&summary), true, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.restore_split(window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    assert!(shell.is_right_pane_visible(window));
                    assert!(!shell.is_conversation_covered(window));
                    assert!(shell.raw_ambient_reply(Pane::Main, window, cx).is_none());

                    window.focus(&shell.focus, cx);
                    assert!(!shell.composer.is_focused(window, cx));
                    let card = shell
                        .cards
                        .get(&art_card_id)
                        .expect("split-pane artifact card");
                    assert!(
                        card.shows_header_ask_for_test(false, false, cx),
                        "split-pane artifact must show Ask action"
                    );
                    assert!(card.trigger_header_ask_for_test(false, false, cx));
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                let shell = shell.read(cx);
                let expected = ReplyTo::artifact(art_id, "City Map".into());
                assert!(!expected.is_open_only);
                assert_eq!(
                    shell.explicit_reply_to(Pane::Main, cx),
                    Some(expected.clone())
                );
                assert_eq!(shell.reply_to(Pane::Main, window, cx), Some(expected));
                assert!(
                    shell.composer.is_focused(window, cx),
                    "explicit artifact reply must focus composer"
                );
                assert!(
                    shell.over.is_none(),
                    "split-pane Ask must not pop a redundant modal dialog"
                );
            })
            .unwrap();
        assert_eq!(
            send_and_take_reply("explicit question about split artifact", window, cx),
            Some(ReplyTo::artifact(art_id, "City Map".into()))
        );

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.open_artifact_from_place(art_id, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, _, cx| {
                shell.update(cx, |shell, cx| {
                    assert_eq!(shell.at, At::Artifact(art_id));
                    let (id, card) = shell
                        .standalone_artifact
                        .as_ref()
                        .expect("standalone artifact mounted");
                    assert_eq!(*id, art_id);
                    assert!(crate::cards::OpenCard::shows_header_ask_for_test(
                        card, true, false, cx
                    ));
                    assert!(crate::cards::OpenCard::trigger_header_ask_for_test(
                        card, true, false, cx
                    ));
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                let s = shell.read(cx);
                assert_eq!(
                    s.at,
                    At::Thread(home_thread),
                    "standalone Ask on active Space must open owning thread"
                );
                assert!(s.over.is_none(), "standalone Ask must not open a modal");
                assert_eq!(
                    s.explicit_reply_to(Pane::Main, cx),
                    Some(ReplyTo::artifact(art_id, "City Map".into()))
                );
                assert!(s.composer.is_focused(window, cx));
            })
            .unwrap();

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let (tx, mut rx) = tokio::sync::oneshot::channel();
                    shell.handle_artifact_compose(
                        Some(home_thread),
                        art_id,
                        "City Map".into(),
                        meh_client::artifact_compose::ArtifactComposeAction::Send {
                            text: "Sync from save".into(),
                        },
                        Some(tx),
                        window,
                        cx,
                    );
                    assert_eq!(rx.try_recv().unwrap(), Ok(()));
                    assert!(
                        shell.blocks_prompt_enter(),
                        "artifact compose must arm prompt_enter_guard on thread composer"
                    );
                    let of = Of::Thread(home_thread);
                    assert_eq!(shell.hub.read(cx).drafts().reply_to(&of), None);
                    assert_eq!(
                        shell
                            .hub
                            .read(cx)
                            .drafts()
                            .artifact_origin(&of)
                            .map(|o| o.artifact),
                        Some(art_id)
                    );
                    assert_eq!(shell.composer.value(cx).as_str(), "Sync from save");
                    assert_eq!(
                        shell.composer.selected_range(cx),
                        "Sync from save".len().."Sync from save".len()
                    );

                    shell.handle_artifact_compose(
                        Some(home_thread),
                        art_id,
                        "City Map".into(),
                        meh_client::artifact_compose::ArtifactComposeAction::Ask,
                        None,
                        window,
                        cx,
                    );
                    assert_eq!(shell.hub.read(cx).drafts().reply_to(&of), None);
                    assert!(shell.hub.read(cx).drafts().artifact_origin(&of).is_some());

                    shell.toasts.clear_for_test();
                    shell.set_explicit_reply(
                        home_thread,
                        ReplyTo::message(
                            meh_proto::id::MessageId::made_at(99),
                            1,
                            String::new(),
                            false,
                        ),
                        None,
                        window,
                        cx,
                    );
                    assert_eq!(shell.hub.read(cx).drafts().reply_to(&of), None);
                    assert!(
                        shell
                            .toasts
                            .has_what_for_test(meh_client::artifact_compose::DRAFT_BLOCKED_REASON)
                    );
                });
            })
            .unwrap();

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let of = Of::Thread(home_thread);
                    shell.hub.update(cx, |hub, cx| {
                        hub.board.set_artifact_origin(&of, None);
                        hub.types(&of, "My note", cx);
                    });
                    shell.follow_draft(Pane::Main, window, cx);
                    shell.handle_artifact_compose(
                        Some(home_thread),
                        art_id,
                        "City Map".into(),
                        meh_client::artifact_compose::ArtifactComposeAction::Send {
                            text: "Sync from save".into(),
                        },
                        None,
                        window,
                        cx,
                    );
                    let expected = "My note\n\nSync from save";
                    assert_eq!(shell.composer.value(cx).as_str(), expected);
                    assert_eq!(
                        shell.composer.selected_range(cx),
                        expected.len()..expected.len(),
                        "cursor must move to the end of appended text"
                    );

                    shell.handle_artifact_compose(
                        Some(home_thread),
                        art_id,
                        "City Map".into(),
                        meh_client::artifact_compose::ArtifactComposeAction::Send {
                            text: "Sync from save".into(),
                        },
                        None,
                        window,
                        cx,
                    );
                    assert_eq!(shell.composer.value(cx).as_str(), expected);
                });
            })
            .unwrap();

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let of = Of::Thread(home_thread);
                    shell.hub.update(cx, |hub, cx| {
                        hub.board.set_artifact_origin(&of, None);
                        hub.types(&of, "With file", cx);
                        let brought = hub
                            .board
                            .drafts()
                            .keeper()
                            .keep(
                                "pic.png",
                                meh_client::drafts::Brings::Bytes(vec![1, 2, 3]),
                                1,
                            )
                            .unwrap();
                        hub.board.attaches(&of, brought);
                        cx.notify();
                    });
                    shell.follow_draft(Pane::Main, window, cx);
                    shell.toasts.clear_for_test();
                    let (tx, mut rx) = tokio::sync::oneshot::channel();
                    shell.handle_artifact_compose(
                        Some(home_thread),
                        art_id,
                        "City Map".into(),
                        meh_client::artifact_compose::ArtifactComposeAction::Send {
                            text: "Should be rejected".into(),
                        },
                        Some(tx),
                        window,
                        cx,
                    );
                    assert_eq!(
                        rx.try_recv().unwrap(),
                        Err(meh_client::artifact_compose::DRAFT_BLOCKED_REASON.to_owned())
                    );
                    assert_eq!(shell.hub.read(cx).drafts().text(&of), "With file");
                    assert!(shell.hub.read(cx).drafts().artifact_origin(&of).is_none());
                    assert!(
                        shell
                            .toasts
                            .has_what_for_test(meh_client::artifact_compose::DRAFT_BLOCKED_REASON)
                    );
                    shell.hub.update(cx, |hub, cx| {
                        for f in hub.board.drafts().attached(&of).to_vec() {
                            hub.board.detaches(&of, f.id);
                        }
                        hub.types(&of, "", cx);
                    });
                    shell.follow_draft(Pane::Main, window, cx);
                });
            })
            .unwrap();

        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.turn_sidebar(window, cx);
                    assert!(shell.is_narrow_workspace(window));
                    shell.select_tab(&art_key, window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    assert!(shell.is_narrow_showing_panel(window));
                    window.focus(&shell.focus, cx);
                    assert!(!shell.composer.is_focused(window, cx));
                    shell.handle_artifact_compose(
                        Some(home_thread),
                        art_id,
                        "City Map".into(),
                        meh_client::artifact_compose::ArtifactComposeAction::Send {
                            text: "Narrow sync".into(),
                        },
                        None,
                        window,
                        cx,
                    );
                    assert!(
                        shell.is_narrow_showing_panel(window),
                        "meh.send in narrow folded panel must not switch away to chat"
                    );
                    assert!(
                        shell.composer.is_focused(window, cx),
                        "meh.send in narrow folded panel must focus composer"
                    );
                    assert_eq!(shell.composer.value(cx).as_str(), "Narrow sync");
                    shell.turn_sidebar(window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;

        let detached_art = ArtifactId::made_at(43);
        let detached_summary = ArtifactSummary {
            id: detached_art,
            kind: ArtifactKind::Widget,
            name: "Detached Dashboard".into(),
            icon: None,
            owner: ThreadId::made_at(999_999),
            owner_device: None,
            ownership_generation: 0,
            latest_version: 1,
            state_rev: 0,
            state_schema_version: 1,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: 1,
            updated_at_ms: 1,
            archived_at_ms: None,
        };
        window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        hub.board.index.beneath(|index| {
                            index
                                .artifacts
                                .insert(detached_art, detached_summary.clone());
                        });
                        hub.types(&Of::New, "Existing unrelated draft", cx);
                    });
                    let (tx, mut rx) = tokio::sync::oneshot::channel();
                    shell.handle_artifact_compose(
                        None,
                        detached_art,
                        "Detached Dashboard".into(),
                        meh_client::artifact_compose::ArtifactComposeAction::Send {
                            text: "Run report".into(),
                        },
                        Some(tx),
                        window,
                        cx,
                    );
                    assert!(
                        matches!(shell.over, Some(Overlay::Dialog(_))),
                        "unrelated New-thread draft must trigger Replace confirm"
                    );
                    shell.dismiss(window, cx);
                    assert!(
                        rx.try_recv().is_err(),
                        "dismissing Replace confirm must drop/reject the send promise"
                    );
                    assert_eq!(
                        shell.hub.read(cx).drafts().text(&Of::New),
                        "Existing unrelated draft"
                    );

                    let (tx2, mut rx2) = tokio::sync::oneshot::channel();
                    shell.handle_artifact_compose(
                        None,
                        detached_art,
                        "Detached Dashboard".into(),
                        meh_client::artifact_compose::ArtifactComposeAction::Send {
                            text: "Run report".into(),
                        },
                        Some(tx2),
                        window,
                        cx,
                    );
                    if let Some(Overlay::Dialog(dialog)) = &mut shell.over {
                        dialog.confirmation.finish_reading_for_test();
                    }
                    shell.agree(window, cx);
                    assert_eq!(rx2.try_recv().unwrap(), Ok(()));
                    assert_eq!(shell.at, At::New(None));
                    assert_eq!(shell.composer.value(cx).as_str(), "Run report");
                    assert_eq!(
                        shell
                            .hub
                            .read(cx)
                            .drafts()
                            .artifact_origin(&Of::New)
                            .map(|o| o.artifact),
                        Some(detached_art)
                    );
                    shell.hub.update(cx, |hub, cx| {
                        hub.board.set_artifact_origin(&Of::New, None);
                        hub.types(&Of::New, "", cx);
                    });
                    shell.go(At::Thread(home_thread), window, cx);
                });
            })
            .unwrap();
        draws(2, window, cx).await;

        window
            .update(cx, |_, _, cx| {
                shell.update(cx, |shell, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        hub.board.index.beneath(|index| {
                            if let Some(listed) = index.threads.get_mut(&home_thread) {
                                listed.summary.expired_at_ms = Some(1);
                            }
                        });
                        cx.notify();
                    });
                    let card = shell
                        .cards
                        .get(&art_card_id)
                        .expect("split-pane artifact card on expired thread");
                    assert!(card.shows_header_ask_for_test(false, false, cx));
                    assert!(card.trigger_header_ask_for_test(false, false, cx));
                });
            })
            .unwrap();
        draws(2, window, cx).await;
        window
            .update(cx, |_, _, cx| {
                let s = shell.read(cx);
                assert!(
                    s.over.is_none(),
                    "expired thread Ask must not open a modal dialog"
                );
                assert!(
                    matches!(s.at, At::New(_)),
                    "expired thread Ask must navigate to New thread"
                );
                assert_eq!(
                    s.composer.value(cx).as_str(),
                    meh_client::artifact_mentions::format_mention(&summary)
                );
                assert!(s.hub.read(cx).drafts().artifact_origin(&Of::New).is_none());
            })
            .unwrap();
        window
            .update(cx, |_, _, cx| {
                shell.update(cx, |shell, cx| {
                    let deletes = meh_client::artifact_commands::ArtifactCommand::new(
                        summary.id,
                        meh_client::artifact_commands::ArtifactChange::Delete,
                    );
                    shell
                        .hub
                        .update(cx, |hub, cx| hub.change_artifact(deletes, cx));
                    let card = shell.cards.get(&art_card_id).unwrap();
                    assert!(
                        !card.shows_header_ask_for_test(false, false, cx),
                        "its tab is gone as soon as it's deleted, not once the gateway answers"
                    );
                });
            })
            .unwrap();
    });
}
