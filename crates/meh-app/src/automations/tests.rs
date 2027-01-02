use super::GlobalTab;
use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::Overlay,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
    automations, subthreads,
    tabs::{Key, Tab},
};
use meh_client_mock::Scenario;
use meh_link::api::automations::AutomationSchedule;
use meh_proto::{
    content::Block,
    id::{AutomationId, PermissionId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use std::{collections::BTreeSet, prelude::v1::test};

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
        self.window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| does(shell, window, cx))
            })
            .unwrap()
    }

    async fn waits(&self, what: &str, cx: &mut AsyncApp, is: impl Fn(&Shell, &App) -> bool) {
        let shell = self.shell.clone();
        until(cx, what, move |cx| is(shell.read(cx), cx).then_some(())).await;
    }

    fn space(&self, name: &str, cx: &mut AsyncApp) -> (SpaceId, ThreadId) {
        self.does(cx, |shell, _, cx| {
            let (id, s) = shell
                .hub
                .read(cx)
                .index
                .spaces
                .iter()
                .find(|(_, s)| s.name == name)
                .expect("seeded space");
            (*id, s.thread_id)
        })
    }
}

fn finish_reading(shell: &mut Shell) {
    if let Some(its) = shell.over.as_mut().and_then(Overlay::confirmation_mut) {
        its.finish_reading_for_test();
    }
}

#[test]
fn format_3_permission_approval_supports_live_overrides_and_inline_validation_errors() {
    runs_in_a_window(
        "automations::tests::format_3_permission_approval",
        Scenario::Automations,
        async move |shell, window, cx| {
            let its = Its { shell, window };
            draws(2, window, cx).await;
            let (_launch_space, launch_thread) = its.space("Launch", cx);
            its.does(cx, |shell, window, cx| {
                shell.go(At::Thread(launch_thread), window, cx);
            });
            draws(2, window, cx).await;

            let perm_id: PermissionId = its.does(cx, |shell, _, cx| {
                *shell
                    .hub
                    .read(cx)
                    .index
                    .permissions
                    .iter()
                    .find(|(_, req)| req.thread == launch_thread && req.format == 3)
                    .expect("waiting FORMAT=3 permission")
                    .0
            });

            its.does(cx, |shell, window, cx| {
                shell.review_permission(launch_thread, perm_id, window, cx);
            });
            its.waits("automation approval dialog loaded", cx, |shell, _| {
                matches!(&shell.over, Some(Overlay::Dialog(d)) if d.automation_form.is_some())
            })
            .await;

            let (kicker, proposed_name) = its.does(cx, |shell, _, cx| {
                let Some(Overlay::Dialog(dialog)) = &shell.over else {
                    panic!("expected dialog");
                };
                let form = dialog.automation_form.as_ref().unwrap();
                (
                    dialog.automation_kicker.clone().unwrap(),
                    form.read(cx).draft().name.clone(),
                )
            });
            assert_eq!(kicker, "Launch requested a new automation");
            assert_eq!(proposed_name, "Daily release readiness check");

            its.does(cx, |shell, window, cx| {
                finish_reading(shell);
                let form = match &shell.over {
                    Some(Overlay::Dialog(d)) => d.automation_form.clone().unwrap(),
                    _ => panic!("expected dialog"),
                };
                form.update(cx, |f, cx| {
                    f.set_options_open(true, cx);
                    assert!(f.is_options_open());
                    f.set_test_values(Some("   "), None, window, cx);
                });
                shell.agree(window, cx);
            });
            draws(2, window, cx).await;
            its.does(cx, |shell, _, _| {
                let Some(Overlay::Dialog(dialog)) = &shell.over else {
                    panic!("dialog must stay open on validation error");
                };
                assert!(dialog.confirmation.trouble.is_some());
            });

            its.does(cx, |shell, window, cx| {
                finish_reading(shell);
                let form = match &shell.over {
                    Some(Overlay::Dialog(d)) => d.automation_form.clone().unwrap(),
                    _ => panic!("expected dialog"),
                };
                form.update(cx, |f, cx| {
                    f.set_test_values(
                        Some("Custom release readiness check"),
                        Some("Check release blockers and Sentry regressions only."),
                        window,
                        cx,
                    );
                    f.set_test_schedule(
                        AutomationSchedule::Interval {
                            every_ms: 3 * automations::HOUR_MS,
                        },
                        cx,
                    );
                });
                shell.agree(window, cx);
            });
            its.waits(
                "dialog closes and automation is created",
                cx,
                |shell, cx| {
                    shell.over.is_none()
                        && shell
                            .hub
                            .read(cx)
                            .index
                            .automations
                            .values()
                            .any(|a| a.name == "Custom release readiness check")
                },
            )
            .await;
            its.does(cx, |shell, _, cx| {
                let created = shell
                    .hub
                    .read(cx)
                    .index
                    .automations
                    .values()
                    .find(|a| a.name == "Custom release readiness check")
                    .unwrap();
                assert_eq!(
                    created.schedule,
                    AutomationSchedule::Interval {
                        every_ms: 3 * automations::HOUR_MS,
                    }
                );
            });
        },
    );
}

#[test]
fn create_edit_pause_run_now_and_delete_automation_flow() {
    runs_in_a_window(
        "automations::tests::create_edit_pause_run_now_delete",
        Scenario::Automations,
        async move |shell, window, cx| {
            let its = Its { shell, window };
            draws(2, window, cx).await;
            let (launch_space, launch_thread) = its.space("Launch", cx);
            let owner = ThreadTarget::Space(launch_space);
            its.does(cx, |shell, window, cx| {
                shell.go(At::Thread(launch_thread), window, cx);
                shell.open_create_automation(Some(owner), window, cx);
            });
            draws(2, window, cx).await;

            its.does(cx, |shell, window, cx| {
                shell.agree(window, cx);
            });
            draws(2, window, cx).await;
            its.does(cx, |shell, _, _| {
                let Some(Overlay::Dialog(dialog)) = &shell.over else {
                    panic!("create dialog must stay open on validation error");
                };
                assert!(dialog.confirmation.trouble.is_some());
            });

            its.does(cx, |shell, window, cx| {
                let form = match &shell.over {
                    Some(Overlay::Dialog(d)) => d.automation_form.clone().unwrap(),
                    _ => panic!("expected create dialog"),
                };
                form.update(cx, |f, cx| {
                    f.set_test_values(
                        Some("Nightly build triage"),
                        Some("Check nightly build logs and report any new failures."),
                        window,
                        cx,
                    );
                });
                shell.agree(window, cx);
            });
            its.waits("new automation created", cx, |shell, cx| {
                shell.over.is_none()
                    && shell
                        .hub
                        .read(cx)
                        .index
                        .automations
                        .values()
                        .any(|a| a.name == "Nightly build triage")
            })
            .await;

            let auto_id: AutomationId = its.does(cx, |shell, _, cx| {
                shell
                    .hub
                    .read(cx)
                    .index
                    .automations
                    .values()
                    .find(|a| a.name == "Nightly build triage")
                    .unwrap()
                    .id
            });

            its.does(cx, |shell, window, cx| {
                shell.go(At::Automations, window, cx);
                shell
                    .automations
                    .update(cx, |view, cx| view.select_automation(auto_id, window, cx));
            });
            its.waits("detail view loaded form", cx, |shell, cx| {
                shell
                    .automations
                    .read(cx)
                    .selected_detail()
                    .is_some_and(|d| d.read(cx).form().is_some())
            })
            .await;

            its.does(cx, |shell, window, cx| {
                let detail = shell.automations.read(cx).selected_detail().unwrap();
                let form = detail.read(cx).form().unwrap();
                form.update(cx, |f, cx| {
                    f.set_test_values(Some("Nightly build & test triage"), None, window, cx);
                });
                detail.update(cx, |d, cx| d.save(window, cx));
            });
            its.waits("automation renamed", cx, |shell, cx| {
                shell
                    .hub
                    .read(cx)
                    .index
                    .automations
                    .get(&auto_id)
                    .is_some_and(|a| a.name == "Nightly build & test triage")
            })
            .await;

            its.does(cx, |shell, window, cx| {
                let detail = shell.automations.read(cx).selected_detail().unwrap();
                let form = detail.read(cx).form().unwrap();
                form.update(cx, |f, cx| {
                    f.set_test_values(Some("Unsaved draft title"), None, window, cx);
                });
                detail.update(cx, |d, cx| d.toggle_pause(window, cx));
            });
            its.waits("automation paused", cx, |shell, cx| {
                shell
                    .hub
                    .read(cx)
                    .index
                    .automations
                    .get(&auto_id)
                    .is_some_and(|a| !a.enabled)
            })
            .await;
            its.does(cx, |shell, _, cx| {
                let detail = shell.automations.read(cx).selected_detail().unwrap();
                let form = detail.read(cx).form().unwrap();
                assert_eq!(form.read(cx).draft().name, "Unsaved draft title");
            });

            let findings_before = its.does(cx, |shell, _, cx| {
                shell.hub.read(cx).index.automation_findings.len()
            });
            its.does(cx, |shell, _, cx| {
                let detail = shell.automations.read(cx).selected_detail().unwrap();
                detail.update(cx, |d, cx| d.run_now(cx));
            });
            its.waits("run now creates finding", cx, |shell, cx| {
                shell.hub.read(cx).index.automation_findings.len() > findings_before
            })
            .await;

            its.does(cx, |shell, _, cx| {
                let detail = shell.automations.read(cx).selected_detail().unwrap();
                detail.update(cx, |d, cx| d.delete_automation(cx));
            });
            its.waits("automation deleted", cx, |shell, cx| {
                !shell.hub.read(cx).index.automations.contains_key(&auto_id)
            })
            .await;
        },
    );
}

#[test]
fn global_automations_inbox_dismiss_and_schedules_view() {
    runs_in_a_window(
        "automations::tests::global_inbox_and_schedules",
        Scenario::Automations,
        async move |shell, window, cx| {
            let its = Its { shell, window };
            draws(2, window, cx).await;
            its.does(cx, |shell, window, cx| {
                shell.go(At::Automations, window, cx);
            });
            draws(2, window, cx).await;

            let (count, attention) = its.does(cx, |shell, _, cx| {
                assert_eq!(shell.at, At::Automations);
                assert_eq!(shell.automations.read(cx).tab(), GlobalTab::Inbox);
                automations::inbox_badge(&shell.hub.read(cx).index)
            });
            assert_eq!(count, 2);
            assert!(attention);

            its.does(cx, |shell, _, cx| {
                shell
                    .automations
                    .update(cx, |v, cx| v.set_tab(GlobalTab::Schedules, cx));
                assert_eq!(shell.automations.read(cx).tab(), GlobalTab::Schedules);
                let grouped = automations::all_grouped(&shell.hub.read(cx).index);
                assert_eq!(grouped.needs_attention.len(), 1);
                assert_eq!(grouped.active.len(), 1);
                assert_eq!(grouped.paused.len(), 1);
            });
            draws(2, window, cx).await;

            its.does(cx, |shell, _, cx| {
                shell
                    .automations
                    .update(cx, |v, cx| v.set_tab(GlobalTab::Inbox, cx));
                let runs: Vec<_> = automations::all_findings(&shell.hub.read(cx).index)
                    .into_iter()
                    .map(|f| f.id)
                    .collect();
                shell.does(
                    meh_link::api::automations::DismissAutomationFindings {
                        runs,
                        automation: None,
                    },
                    cx,
                );
            });
            its.waits("findings dismissed", cx, |shell, cx| {
                automations::all_findings(&shell.hub.read(cx).index).is_empty()
            })
            .await;
        },
    );
}

#[expect(clippy::disallowed_methods, reason = "it checks the request itself")]
#[test]
fn space_overview_side_panel_card_and_unpromoted_run_reply_to_promote() {
    runs_in_a_window(
        "automations::tests::space_side_panel_and_reply_to_promote",
        Scenario::Automations,
        async move |shell, window, cx| {
            let its = Its { shell, window };
            draws(2, window, cx).await;
            let (launch_space, launch_thread) = its.space("Launch", cx);
            its.does(cx, |shell, window, cx| {
                shell.go(At::Thread(launch_thread), window, cx);
            });
            draws(2, window, cx).await;

            let (run_thread, auto_summary) = its.does(cx, |shell, _, cx| {
                let index = &shell.hub.read(cx).index;
                let run_thread = index
                    .threads
                    .iter()
                    .find(|(_, l)| l.automation.is_some_and(|a| !a.promoted))
                    .map(|(id, _)| *id)
                    .expect("seeded unpromoted run");
                let sidebar_threads: BTreeSet<ThreadId> = shell
                    .sidebar
                    .read(cx)
                    .sections(cx)
                    .into_iter()
                    .flat_map(|s| s.rows.into_iter().map(|r| r.thread))
                    .collect();
                assert!(!sidebar_threads.contains(&run_thread));
                let sub = subthreads::section(index, launch_thread, &BTreeSet::new(), 0);
                let sub_ids: BTreeSet<ThreadId> = sub
                    .into_iter()
                    .flat_map(|s| s.groups.into_iter().flat_map(|g| g.rows))
                    .map(|r| r.thread)
                    .collect();
                assert!(!sub_ids.contains(&run_thread));

                let summary = automations::for_owner(index, ThreadTarget::Space(launch_space))
                    .into_iter()
                    .next()
                    .unwrap()
                    .clone();
                (run_thread, summary)
            });

            its.does(cx, |shell, window, cx| {
                shell.open_tab_where(Tab::automation(&auto_summary), false, window, cx);
            });
            draws(2, window, cx).await;
            its.does(cx, |shell, _, _| {
                assert_eq!(
                    shell.side.tabs.split_active_key(),
                    Some(&Key::Automation(auto_summary.id))
                );
            });

            its.does(cx, |shell, window, cx| {
                shell.go(At::Thread(run_thread), window, cx);
                shell.hub.update(cx, |hub, cx| {
                    let link = hub.link.clone().unwrap();
                    let asked = meh_link::api::threads::SendMessage {
                        thread: run_thread,
                        id: meh_proto::id::MessageId::made_at(meh_client::now_ms()),
                        content: vec![Block::text("Please dig deeper into MEH-4182")],
                        reply_to: None,
                        seen: None,
                    };
                    drop(link.tell(asked));
                    cx.notify();
                });
            });
            its.waits("run promoted and adopted under Space", cx, |shell, cx| {
                let index = &shell.hub.read(cx).index;
                index.threads.get(&run_thread).is_some_and(|listed| {
                    listed.automation.is_some_and(|a| a.promoted)
                        && listed.summary.parent == Some(launch_thread)
                })
            })
            .await;

            its.does(cx, |shell, _, cx| {
                let index = &shell.hub.read(cx).index;
                let sub = subthreads::section(index, launch_thread, &BTreeSet::new(), 0)
                    .expect("space subthreads");
                let sub_ids: BTreeSet<ThreadId> = sub
                    .groups
                    .into_iter()
                    .flat_map(|g| g.rows)
                    .map(|r| r.thread)
                    .collect();
                assert!(sub_ids.contains(&run_thread));
            });
        },
    );
}
