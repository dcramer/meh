use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::Overlay,
    page_keys::KeySource,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client_mock::Scenario;
use meh_link::api::{Hidden, connectors::FinishSignIn, views::Saw};
use meh_proto::{
    artifact::{ArtifactKind, ArtifactSummary},
    extension::ExtensionId,
    id::{ArtifactId, ThreadId},
    ui::View,
};
use serde_json::json;
use std::prelude::v1::test;

const SHARE_EXTENSION: &str = "own:meh-public-artifacts";

fn add_artifact(shell: &mut Shell, cx: &mut Context<Shell>) -> ArtifactId {
    let artifact = ArtifactId::made_at(1_700_000_000_000);
    shell.hub.update(cx, |hub, cx| {
        hub.board.index.beneath(|index| {
            index.artifacts.insert(
                artifact,
                ArtifactSummary {
                    id: artifact,
                    kind: ArtifactKind::Widget,
                    owner: ThreadId::made_at(1),
                    owner_device: None,
                    ownership_generation: 0,
                    name: "Release Dashboard".to_owned(),
                    icon: None,
                    latest_version: 2,
                    state_schema_version: 1,
                    state_rev: 1,
                    has_errors: false,
                    is_sandboxed: false,
                    created_at_ms: 1_700_000_000_000,
                    updated_at_ms: 1_700_000_000_000,
                    archived_at_ms: None,
                },
            );
        });
        cx.notify();
    });
    artifact
}

fn loaded_view(shell: &Shell) -> Option<View> {
    let dialog = shell.artifact_extension.as_ref()?;
    let (_, looked) = dialog.looked();
    match &looked?.is {
        Saw::View(view) => Some((**view).clone()),
        Saw::Failed(_) => None,
    }
}

#[test]
fn artifact_extension_modal_occludes_webviews_runs_actions_and_dismisses() {
    let name = "overlays::artifact_extension::tests::\
        artifact_extension_modal_occludes_webviews_runs_actions_and_dismisses";
    runs_in_a_window(name, Scenario::default(), async move |shell, window, cx| {
        let does = |cx: &mut AsyncApp,
                    run: &dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)| {
            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| run(shell, window, cx));
                })
                .unwrap();
        };

        let artifact = window
            .update(cx, |_, _, cx| shell.update(cx, add_artifact))
            .unwrap();
        draws(2, window, cx).await;

        does(cx, &move |shell, window, cx| {
            assert!(!shell.has_artifact_extension_dialog());
            assert!(!shell.covers_pages(KeySource::ExtensionPage, cx));
            shell.open_artifact_extension(artifact, SHARE_EXTENSION.to_owned(), window, cx);
        });

        until(cx, "unpublished share view", |cx| {
            let view = loaded_view(shell.read(cx))?;
            format!("{view:?}")
                .contains("Publish publicly")
                .then_some(())
        })
        .await;
        draws(2, window, cx).await;

        does(cx, &move |shell, window, cx| {
            let dialog = shell
                .artifact_extension
                .as_ref()
                .expect("dialog should be open");
            assert_eq!(dialog.artifact, artifact);
            assert_eq!(dialog.extension, SHARE_EXTENSION);
            assert_eq!(dialog.name, "Share publicly");
            assert!(
                shell.covers_pages(KeySource::ExtensionPage, cx),
                "artifact webviews must be marked covered while modal is open"
            );
            let holes = shell.holes.0.borrow();
            assert!(
                holes
                    .iter()
                    .any(|bounds| bounds.size.width >= px(280.) && bounds.size.height >= px(120.)),
                "modal dialog must record a hole covering the dialog box so native webviews never paint on top: {holes:?}"
            );
            assert!(
                dialog.focus.contains_focused(window, cx),
                "modal dialog should hold focus"
            );
        });

        does(cx, &|shell, window, cx| {
            shell.show_menu_of(
                "",
                point(px(400.), px(300.)),
                vec![crate::overlays::Line::new(
                    "Exclude data (empty template)",
                    |shell, window, cx| {
                        shell.pick_in_artifact_extension(
                            "pick-data".to_owned(),
                            Some(json!({ "include_state": false })),
                            meh_client::views::SelectAction::Opens(Some(
                                json!({ "include_state": false }),
                            )),
                            None,
                            window,
                            cx,
                        );
                    },
                )],
                window,
                cx,
            );
            assert!(matches!(shell.over, Some(Overlay::List(_))));
            assert!(shell.has_artifact_extension_dialog());
            shell.escape = crate::escape_key::EscapeKey::default();
            shell.escape("test-pick-menu", window, cx);
            assert!(shell.over.is_none());
            assert!(shell.has_artifact_extension_dialog());
        });
        draws(1, window, cx).await;

        does(cx, &|shell, window, cx| {
            shell.pick_in_artifact_extension(
                "pick-data".to_owned(),
                Some(json!({ "include_state": false })),
                meh_client::views::SelectAction::Opens(Some(json!({ "include_state": false }))),
                None,
                window,
                cx,
            );
        });
        until(cx, "exclude-state share view", |cx| {
            let view = loaded_view(shell.read(cx))?;
            format!("{view:?}")
                .contains("\"include_state\": Bool(false)")
                .then_some(())
        })
        .await;
        draws(1, window, cx).await;

        does(cx, &|shell, window, cx| {
            let seen = shell.artifact_extension.as_ref().and_then(|d| d.seen());
            shell.run_artifact_extension_action(
                json!({ "does": "publish", "about": { "include_state": true } }),
                None,
                false,
                "Publish publicly".to_owned(),
                seen,
                window,
                cx,
            );
        });
        until(cx, "published share view", |cx| {
            let view = loaded_view(shell.read(cx))?;
            format!("{view:?}").contains("CopyField").then_some(())
        })
        .await;
        draws(2, window, cx).await;

        does(cx, &|shell, window, cx| {
            let seen = shell.artifact_extension.as_ref().and_then(|d| d.seen());
            shell.run_artifact_extension_action(
                json!({ "does": "unpublish" }),
                Some("Take down this public link?".to_owned()),
                true,
                "Unpublish".to_owned(),
                seen,
                window,
                cx,
            );
            assert!(
                matches!(shell.over, Some(Overlay::Dialog(ref d)) if d.removes),
                "destructive confirm dialog should open with removal styling in overlay stack above modal"
            );
            assert!(
                shell.has_artifact_extension_dialog(),
                "modal should remain open beneath confirmation dialog"
            );
        });
        draws(1, window, cx).await;

        does(cx, &|shell, window, cx| {
            shell.escape = crate::escape_key::EscapeKey::default();
            shell.escape("test-confirm", window, cx);
            assert!(shell.over.is_none());
            assert!(shell.has_artifact_extension_dialog());
        });
        draws(1, window, cx).await;

        does(cx, &|shell, window, cx| {
            let seen = shell.artifact_extension.as_ref().and_then(|d| d.seen());
            shell.run_artifact_extension_action(
                json!({ "does": "unpublish" }),
                Some("Take down this public link?".to_owned()),
                true,
                "Unpublish".to_owned(),
                seen,
                window,
                cx,
            );
            shell.agree(window, cx);
        });
        until(cx, "unpublished view after unpublish", |cx| {
            let view = loaded_view(shell.read(cx))?;
            format!("{view:?}")
                .contains("Publish publicly")
                .then_some(())
        })
        .await;
        draws(1, window, cx).await;

        does(cx, &|shell, window, cx| {
            shell.escape = crate::escape_key::EscapeKey::default();
            shell.escape("test-modal", window, cx);
            assert!(!shell.has_artifact_extension_dialog());
            assert!(!shell.covers_pages(KeySource::ExtensionPage, cx));
        });
        draws(1, window, cx).await;

        does(cx, &move |shell, window, cx| {
            shell.open_artifact_extension(artifact, SHARE_EXTENSION.to_owned(), window, cx);
        });
        draws(2, window, cx).await;
        window
            .update(cx, |_, window, cx| {
                let down = MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(8.), px(8.)),
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                };
                window.dispatch_event(PlatformInput::MouseDown(down), cx);
            })
            .unwrap();
        draws(1, window, cx).await;
        does(cx, &|shell, _, cx| {
            assert!(
                !shell.has_artifact_extension_dialog(),
                "clicking backdrop outside dialog should dismiss modal"
            );
            assert!(!shell.covers_pages(KeySource::ExtensionPage, cx));
        });

        does(cx, &move |shell, window, cx| {
            shell.open_artifact_extension(artifact, SHARE_EXTENSION.to_owned(), window, cx);
        });
        draws(2, window, cx).await;
        does(cx, &|shell, window, cx| {
            shell.a_page_was_pressed(window, cx);
            assert!(
                !shell.has_artifact_extension_dialog(),
                "clicking covered webview should dismiss modal"
            );
            assert!(!shell.covers_pages(KeySource::ExtensionPage, cx));
        });

        does(cx, &move |shell, window, cx| {
            shell.open_artifact_extension(artifact, SHARE_EXTENSION.to_owned(), window, cx);
            assert!(shell.has_artifact_extension_dialog());
            shell.go(At::Artifact(artifact), window, cx);
            assert!(!shell.has_artifact_extension_dialog());
        });
        draws(1, window, cx).await;

        does(cx, &move |shell, window, cx| {
            shell.open_artifact_extension(artifact, SHARE_EXTENSION.to_owned(), window, cx);
            assert!(shell.has_artifact_extension_dialog());
            assert!(shell.covers_pages(KeySource::ExtensionPage, cx));
            let saved_views = shell.hub.read(cx).board.index.views.clone();
            shell.hub.update(cx, |hub, cx| {
                hub.board.index.beneath(|index| {
                    index.views = None;
                });
                cx.notify();
            });
            shell.follow_artifact_extension_dialog(window, cx);
            assert!(
                shell.has_artifact_extension_dialog(),
                "unloaded views should not prematurely close the modal"
            );
            shell.hub.update(cx, |hub, cx| {
                hub.board.index.beneath(|index| {
                    index.views = saved_views;
                });
                cx.notify();
            });
            let seen = shell.artifact_extension.as_ref().and_then(|d| d.seen());
            shell.run_artifact_extension_action(
                json!({ "does": "unpublish" }),
                Some("Take down this public link?".to_owned()),
                true,
                "Unpublish".to_owned(),
                seen,
                window,
                cx,
            );
            assert!(matches!(shell.over, Some(Overlay::Dialog(_))));
            shell.hub.update(cx, |hub, cx| {
                hub.board.index.beneath(|index| {
                    index.artifacts.remove(&artifact);
                });
                cx.notify();
            });
            shell.follow_artifact_extension_dialog(window, cx);
            assert!(
                !shell.has_artifact_extension_dialog(),
                "deleting the artifact should close its open extension modal"
            );
            assert!(
                shell.over.is_none(),
                "closing the modal on deletion must also clear stacked confirm overlays"
            );
            assert!(!shell.covers_pages(KeySource::ExtensionPage, cx));
        });
    });
}

#[test]
fn a_signed_out_share_dialog_signs_in_and_then_publishes() {
    let name = "overlays::artifact_extension::tests::\
        a_signed_out_share_dialog_signs_in_and_then_publishes";
    runs_in_a_window(name, Scenario::SignIns, async move |shell, window, cx| {
        let artifact = window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    let artifact = add_artifact(shell, cx);
                    shell.open_artifact_extension(artifact, SHARE_EXTENSION.to_owned(), window, cx);
                    artifact
                })
            })
            .unwrap();
        let signs_in = until(cx, "signed-out share view", |cx| {
            loaded_view(shell.read(cx)).filter(View::has_sign_ins)
        })
        .await;
        assert!(!format!("{signs_in:?}").contains("Publish publicly"));
        draws(2, window, cx).await;

        let link = shell.read_with(cx, |shell, cx| shell.hub.read(cx).board.link.clone());
        let connector = SHARE_EXTENSION.parse::<ExtensionId>().unwrap().into();
        let back = Hidden("http://127.0.0.1/auth/callback?code=mock".to_owned());
        #[expect(
            clippy::disallowed_methods,
            reason = "the browser finishes a sign-in, not the app"
        )]
        let finishes = link
            .expect("the mock gateway")
            .tell(FinishSignIn { connector, back });
        finishes.await.unwrap();
        until(cx, "share view once signed in", |cx| {
            let view = loaded_view(shell.read(cx))?;
            format!("{view:?}")
                .contains("Publish publicly")
                .then_some(())
        })
        .await;
        let is_same = shell.read_with(cx, |shell, _| {
            shell.artifact_extension.as_ref().map(|its| its.artifact) == Some(artifact)
        });
        assert!(is_same, "the dialog stays open while you sign in");
    });
}
