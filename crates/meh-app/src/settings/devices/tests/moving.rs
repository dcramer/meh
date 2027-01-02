use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::{Overlay, stop_threads::StopTiming, then},
    shell::Shell,
};
use gpui_kit::*;
use meh_client_mock::{Mock, Scenario};
use meh_link::api::gateway_migration::BlockingThread;
use meh_proto::id::{DeviceId, ThreadId};
use std::{net::TcpListener, prelude::v1::test, time::Duration};

const WORK: &str = "Speed up invoice export queries";
const GATEWAY_WORK: &str = "Coalesce token refresh requests";

fn mock_of(app: &App) -> Mock {
    crate::app_state::hub(app)
        .read(app)
        .mock()
        .expect("a mock gateway")
}

struct Shown {
    threads: Vec<BlockingThread>,
    notice: Option<String>,
    heading: Option<String>,
    stopping: bool,
    stop_label: String,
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
        self.window
            .update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| does(shell, window, cx))
            })
            .unwrap()
    }

    fn mock(&self, cx: &mut AsyncApp) -> Mock {
        cx.update(|app| mock_of(app))
    }

    fn target(&self, cx: &mut AsyncApp) -> (DeviceId, String) {
        self.does(cx, |shell, _, cx| {
            let hub = shell.hub.read(cx);
            let (id, device) = hub
                .index
                .state
                .devices
                .iter()
                .find(|(_, device)| device.name == "studio")
                .expect("studio");
            (*id, device.name.clone())
        })
    }

    fn thread(&self, cx: &mut AsyncApp, title: &str) -> ThreadId {
        self.does(cx, |shell, _, cx| {
            let hub = shell.hub.read(cx);
            let (id, _) = hub
                .index
                .threads
                .iter()
                .find(|(_, listed)| listed.summary.title == title)
                .expect("the thread");
            *id
        })
    }

    fn listener(&self, cx: &mut AsyncApp) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        self.mock(cx).move_address(address);
        Box::leak(Box::new(listener));
    }

    fn finish_all(&self, cx: &mut AsyncApp) {
        let running: Vec<_> = self.does(cx, |shell, _, cx| {
            let hub = shell.hub.read(cx);
            let running = hub.index.threads.iter();
            running
                .filter(|(_, listed)| listed.status.is_running)
                .map(|(id, _)| *id)
                .collect()
        });
        let mock = self.mock(cx);
        for thread in running {
            mock.finish_turn(thread);
        }
    }

    async fn idle(&self, cx: &mut AsyncApp) {
        until(cx, "no running threads", |cx| {
            let shell = self.shell.read(cx);
            let running = shell
                .hub
                .read(cx)
                .index
                .threads
                .values()
                .any(|listed| listed.status.is_running);
            (!running).then_some(())
        })
        .await;
        draws(2, self.window, cx).await;
    }

    async fn start(&self, cx: &mut AsyncApp, title: &str) -> ThreadId {
        let thread = self.thread(cx, title);
        self.mock(cx).start_turn(thread);
        until(cx, "thread running", |cx| {
            let shell = self.shell.read(cx);
            let running = shell
                .hub
                .read(cx)
                .index
                .threads
                .get(&thread)
                .is_some_and(|listed| listed.status.is_running);
            running.then_some(())
        })
        .await;
        draws(2, self.window, cx).await;
        thread
    }

    fn open_move(&self, cx: &mut AsyncApp, to: DeviceId, name: &str) {
        let name = name.to_owned();
        self.does(cx, |shell, window, cx| {
            shell.confirm_move(to, name, window, cx);
        });
    }

    async fn asked_blockers(&self, cx: &mut AsyncApp, to: DeviceId) {
        until(cx, "move blockers asked", |cx| {
            let mock = mock_of(cx);
            mock.blocker_requests().contains(&to).then_some(())
        })
        .await;
        draws(2, self.window, cx).await;
    }

    async fn blockers_loaded(&self, cx: &mut AsyncApp) {
        until(cx, "move blockers shown", |cx| {
            let shell = self.shell.read(cx);
            let shown = matches!(
                &shell.over,
                Some(Overlay::Dialog(dialog)) if dialog.stop_threads.is_some()
            );
            shown.then_some(())
        })
        .await;
        draws(2, self.window, cx).await;
    }

    fn shown(&self, cx: &mut AsyncApp) -> Option<Shown> {
        self.does(cx, |shell, _, _| {
            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                return None;
            };
            let stop = dialog.stop_threads.as_ref()?;
            Some(Shown {
                threads: stop.threads(),
                notice: stop.notice.clone(),
                heading: stop.heading(),
                stopping: stop.is_stopping,
                stop_label: stop.stop_label.clone(),
            })
        })
    }

    fn dialog_title(&self, cx: &mut AsyncApp) -> Option<String> {
        self.does(cx, |shell, _, _| match &shell.over {
            Some(Overlay::Dialog(dialog)) => Some(dialog.title.clone()),
            _ => None,
        })
    }

    fn dialog_button(&self, cx: &mut AsyncApp) -> Option<String> {
        self.does(cx, |shell, _, _| match &shell.over {
            Some(Overlay::Dialog(dialog)) => Some(match &dialog.stop_threads {
                Some(stop) if stop.is_stopping => "Stopping".to_owned(),
                Some(stop) if !stop.threads().is_empty() => stop.stop_label.clone(),
                _ => dialog.button.clone(),
            }),
            _ => None,
        })
    }

    fn trouble(&self, cx: &mut AsyncApp) -> Option<String> {
        self.does(cx, |shell, _, _| match &shell.over {
            Some(Overlay::Dialog(dialog)) => dialog.confirmation.trouble.clone(),
            _ => None,
        })
    }

    fn revision(&self, cx: &mut AsyncApp) -> Option<usize> {
        self.does(cx, |shell, _, _| match &shell.over {
            Some(Overlay::Dialog(dialog)) => Some(dialog.confirmation.revision),
            _ => None,
        })
    }

    fn finish_reading(&self, cx: &mut AsyncApp) {
        self.does(cx, |shell, _, _| {
            if let Some(Overlay::Dialog(dialog)) = &mut shell.over {
                dialog.confirmation.finish_reading_for_test();
            }
        });
    }

    fn hold_reading(&self, cx: &mut AsyncApp) {
        self.does(cx, |shell, _, _| {
            if let Some(Overlay::Dialog(dialog)) = &mut shell.over {
                dialog.confirmation.still_reading_for_test();
            }
        });
    }

    fn agree(&self, cx: &mut AsyncApp) {
        self.finish_reading(cx);
        self.does(cx, |shell, window, cx| shell.agree(window, cx));
    }

    fn controls(&self, cx: &mut AsyncApp) -> Vec<(String, Bounds<Pixels>)> {
        self.window
            .update(cx, |_, window, cx| {
                crate::ui_inspector::CONTROLS.with_borrow_mut(Vec::clear);
                window.refresh();
                window.draw(cx).clear(cx);
                crate::ui_inspector::CONTROLS.with_borrow(|controls| {
                    controls
                        .iter()
                        .map(|(name, [whole, _])| (name.to_string(), *whole))
                        .collect()
                })
            })
            .unwrap()
    }

    fn button_bounds(&self, cx: &mut AsyncApp, name: &str) -> Bounds<Pixels> {
        let controls = self.controls(cx);
        let (_, bounds) = controls
            .iter()
            .rev()
            .find(|(label, _)| label == name)
            .unwrap_or_else(|| panic!("no {name:?} button in {controls:?}"));
        *bounds
    }

    fn button_at(&self, cx: &mut AsyncApp, name: &str) -> Point<Pixels> {
        self.button_bounds(cx, name).center()
    }

    fn mouse_down(&self, cx: &mut AsyncApp, at: Point<Pixels>) {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        self.window
            .update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::MouseDown(down), cx);
            })
            .unwrap();
    }

    fn mouse_up(&self, cx: &mut AsyncApp, at: Point<Pixels>) {
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count: 1,
        };
        self.window
            .update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::MouseUp(up), cx);
            })
            .unwrap();
    }

    async fn mouse_up_at(&self, cx: &mut AsyncApp, at: Point<Pixels>) {
        self.mouse_up(cx, at);
        draws(2, self.window, cx).await;
    }

    async fn click_at(&self, cx: &mut AsyncApp, at: Point<Pixels>, click_count: usize) {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count,
            first_mouse: false,
        };
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::default(),
            click_count,
        };
        self.window
            .update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::MouseDown(down), cx);
                window.dispatch_event(PlatformInput::MouseUp(up), cx);
            })
            .unwrap();
        draws(2, self.window, cx).await;
    }

    async fn click(&self, cx: &mut AsyncApp, name: &str) {
        let at = self.button_at(cx, name);
        self.click_at(cx, at, 1).await;
    }

    async fn double_click_at(&self, cx: &mut AsyncApp, at: Point<Pixels>) {
        for count in [1, 2] {
            let down = MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: count,
                first_mouse: false,
            };
            let up = MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: count,
            };
            self.window
                .update(cx, |_, window, cx| {
                    window.dispatch_event(PlatformInput::MouseDown(down), cx);
                    window.dispatch_event(PlatformInput::MouseUp(up), cx);
                })
                .unwrap();
        }
        draws(2, self.window, cx).await;
    }

    async fn press_enter(&self, cx: &mut AsyncApp) {
        let key = Keystroke::parse("enter").unwrap();
        self.window
            .update(cx, |_, window, cx| window.dispatch_keystroke(key, cx))
            .unwrap();
        draws(2, self.window, cx).await;
    }

    fn hurry_stopping(&self, cx: &mut AsyncApp, every: Duration, give_up_after: Duration) {
        self.does(cx, |shell, _, _| {
            if let Some(Overlay::Dialog(dialog)) = &mut shell.over
                && let Some(stop) = dialog.stop_threads.as_mut()
            {
                stop.timing = StopTiming {
                    every,
                    give_up_after,
                };
            }
        });
    }

    async fn wait(&self, cx: &mut AsyncApp, duration: Duration) {
        cx.background_executor().timer(duration).await;
        draws(2, self.window, cx).await;
    }

    fn dismiss(&self, cx: &mut AsyncApp) {
        self.does(cx, |shell, window, cx| shell.dismiss(window, cx));
    }

    fn is_open(&self, cx: &mut AsyncApp) -> bool {
        self.does(cx, |shell, _, _| shell.over.is_some())
    }

    async fn waits_for(
        &self,
        cx: &mut AsyncApp,
        what: &str,
        mut check: impl FnMut(&Shell, &Mock) -> bool,
    ) {
        until(cx, what, |cx| {
            let mock = mock_of(cx);
            let shell = self.shell.read(cx);
            check(shell, &mock).then_some(())
        })
        .await;
        draws(2, self.window, cx).await;
    }
}

#[test]
fn nothing_running_is_the_same_confirmation() {
    runs_in_a_window(
        "settings::devices::tests::moving::nothing_running_is_the_same_confirmation",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.open_move(cx, to, &name);
            draws(2, window, cx).await;
            its.asked_blockers(cx, to).await;
            assert!(its.shown(cx).is_none(), "today's dialog");
            assert_eq!(
                its.dialog_title(cx).as_deref(),
                Some("Make studio your gateway?")
            );
            assert_eq!(
                its.dialog_button(cx).as_deref(),
                Some("Make it the gateway")
            );
            its.dismiss(cx);
            draws(2, window, cx).await;
            assert!(!its.is_open(cx));
            assert!(its.mock(cx).stop_requests().is_empty());
        },
    );
}

#[test]
fn cancel_stops_nothing() {
    runs_in_a_window(
        "settings::devices::tests::moving::cancel_stops_nothing",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            let work = its.thread(cx, WORK);
            its.finish_all(cx);
            its.idle(cx).await;
            its.start(cx, WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let shown = its.shown(cx).expect("running thread shown");
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, work);
            its.dismiss(cx);
            draws(2, window, cx).await;
            assert!(!its.is_open(cx));
            assert!(its.mock(cx).stop_requests().is_empty());
            assert!(its.mock(cx).move_requests().is_empty());
            let running = its.does(cx, |shell, _, cx| {
                shell
                    .hub
                    .read(cx)
                    .index
                    .threads
                    .get(&work)
                    .is_some_and(|listed| listed.status.is_running)
            });
            assert!(running, "cancel left the turn alone");
        },
    );
}

#[test]
fn one_running_thread_stops_then_moves() {
    runs_in_a_window(
        "settings::devices::tests::moving::one_running_thread_stops_then_moves",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            let work = its.thread(cx, WORK);
            its.finish_all(cx);
            its.idle(cx).await;
            its.start(cx, WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let shown = its.shown(cx).expect("running thread shown");
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, work);
            assert_eq!(shown.threads[0].title, WORK);
            assert_eq!(shown.threads[0].device_name, "studio");
            assert_eq!(shown.stop_label, "Stop and move");
            assert_eq!(its.dialog_button(cx).as_deref(), Some("Stop and move"));
            its.agree(cx);
            its.waits_for(cx, "gateway moved", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            assert_eq!(its.mock(cx).stop_requests(), [work]);
        },
    );
}

#[test]
fn several_on_both_devices_are_listed_and_stopped() {
    runs_in_a_window(
        "settings::devices::tests::moving::several_on_both_devices_are_listed_and_stopped",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            let gateway = its.start(cx, GATEWAY_WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let shown = its.shown(cx).expect("running threads shown");
            let mut listed: Vec<_> = shown
                .threads
                .iter()
                .map(|it| (it.thread, it.title.as_str(), it.device_name.as_str()))
                .collect();
            listed.sort();
            let mut expected = vec![(work, WORK, "studio"), (gateway, GATEWAY_WORK, "macbook")];
            expected.sort();
            assert_eq!(listed, expected);
            its.agree(cx);
            its.waits_for(cx, "gateway moved", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            let mut stops = its.mock(cx).stop_requests();
            stops.sort();
            let mut expected = vec![gateway, work];
            expected.sort();
            assert_eq!(stops, expected);
        },
    );
}

#[test]
fn a_thread_starting_in_between_is_shown_not_stopped() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_thread_starting_in_between_is_shown_not_stopped",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.open_move(cx, to, &name);
            its.asked_blockers(cx, to).await;
            assert!(its.shown(cx).is_none());
            let thread = its.start(cx, GATEWAY_WORK).await;
            its.agree(cx);
            until(cx, "thread shown in the same dialog", |cx| {
                let view = its.shell.read(cx);
                let Some(Overlay::Dialog(dialog)) = &view.over else {
                    return None;
                };
                dialog.stop_threads.as_ref()?;
                Some(())
            })
            .await;
            draws(2, window, cx).await;
            assert!(its.is_open(cx));
            assert!(
                its.mock(cx).stop_requests().is_empty(),
                "it never stops a thread it hasn't shown"
            );
            let shown = its.shown(cx).expect("started thread shown");
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, thread);
            assert_eq!(
                shown.notice.as_deref(),
                Some("Another thread started running.")
            );
            its.agree(cx);
            its.waits_for(cx, "gateway moved", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            assert_eq!(its.mock(cx).stop_requests(), [thread]);
        },
    );
}

#[test]
fn a_stop_that_does_not_finish_waits_and_can_be_cancelled() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_stop_that_does_not_finish_waits_and_can_be_cancelled",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.mock(cx).ignore_stop(work);
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let asked = its.mock(cx).blocker_requests().len();
            its.hurry_stopping(cx, Duration::from_millis(20), Duration::from_secs(5));
            its.agree(cx);
            its.waits_for(cx, "stop requested", |_, mock| {
                mock.stop_requests() == [work]
            })
            .await;
            until(cx, "stopping checks again", |cx| {
                let mock = mock_of(cx);
                (mock.blocker_requests().len() >= asked + 2).then_some(())
            })
            .await;
            assert!(its.is_open(cx));
            assert!(its.shown(cx).is_some_and(|shown| shown.stopping));
            assert_eq!(its.dialog_button(cx).as_deref(), Some("Stopping"));
            assert!(its.mock(cx).move_requests().is_empty());
            its.dismiss(cx);
            draws(2, window, cx).await;
            assert!(!its.is_open(cx));
            let queried = its.mock(cx).blocker_requests().len();
            its.mock(cx).finish_turn(work);
            its.wait(cx, Duration::from_millis(150)).await;
            assert_eq!(
                its.mock(cx).blocker_requests().len(),
                queried,
                "closing the dialog ends the wait"
            );
            assert!(its.mock(cx).move_requests().is_empty());
        },
    );
}

#[test]
fn a_move_failing_after_stop_says_both() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_move_failing_after_stop_says_both",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.mock(cx).fail_move(Some("the disk is full"));
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            its.agree(cx);
            until(cx, "toast says both", |cx| {
                let view = its.shell.read(cx);
                let toast = view.toasts.has_toast_for_test(
                    "Stopped “Speed up invoice export queries”, but couldn't move your gateway",
                    "the disk is full",
                );
                toast.then_some(())
            })
            .await;
            assert!(!its.is_open(cx));
            assert_eq!(its.mock(cx).stop_requests(), [work]);
        },
    );
}

#[test]
fn an_older_gateway_keeps_todays_message() {
    runs_in_a_window(
        "settings::devices::tests::moving::an_older_gateway_keeps_todays_message",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.start(cx, WORK).await;
            its.mock(cx).older_gateway();
            its.open_move(cx, to, &name);
            its.asked_blockers(cx, to).await;
            assert!(its.shown(cx).is_none(), "it falls back to today's dialog");
            assert_eq!(
                its.dialog_button(cx).as_deref(),
                Some("Make it the gateway")
            );
            its.agree(cx);
            until(cx, "old message shown", |cx| {
                let view = its.shell.read(cx);
                let toast = view.toasts.has_toast_for_test(
                    "Couldn't move your gateway",
                    "studio is running a thread. Wait for it to finish, or stop it",
                );
                toast.then_some(())
            })
            .await;
            assert!(!its.is_open(cx));
            assert!(its.mock(cx).stop_requests().is_empty());
        },
    );
}

#[test]
fn a_left_behind_background_task_is_still_stopped_then_moved() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_left_behind_background_task_is_still_stopped_then_moved",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            let work = its.thread(cx, WORK);
            its.finish_all(cx);
            its.idle(cx).await;
            its.mock(cx).leave_background(work);
            until(cx, "left background task in the index", |cx| {
                let shell = its.shell.read(cx);
                let has_background = shell
                    .hub
                    .read(cx)
                    .index
                    .threads
                    .get(&work)
                    .is_some_and(|listed| !listed.summary.background.is_empty());
                has_background.then_some(())
            })
            .await;
            draws(2, window, cx).await;
            let is_running = its.does(cx, |shell, _, cx| {
                shell
                    .hub
                    .read(cx)
                    .index
                    .threads
                    .get(&work)
                    .is_some_and(|listed| listed.status.is_running)
            });
            assert!(!is_running, "a left task is not a running turn");
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let shown = its.shown(cx).expect("the left task is still shown");
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, work);
            assert_eq!(its.dialog_button(cx).as_deref(), Some("Stop and move"));
            its.agree(cx);
            its.waits_for(cx, "gateway moved", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            assert_eq!(its.mock(cx).stop_requests(), [work]);
        },
    );
}

#[test]
fn a_blocker_missing_from_the_index_is_stopped_and_cleared() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_blocker_missing_from_the_index_is_stopped_and_cleared",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let hidden = ThreadId::made_at(999);
            its.mock(cx).add_hidden_blocker(hidden, to);
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let shown = its.shown(cx).expect("hidden blocker shown");
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, hidden);
            assert_eq!(shown.threads[0].title, "");
            assert_eq!(shown.threads[0].device_name, "studio");
            assert_eq!(its.dialog_button(cx).as_deref(), Some("Stop and move"));
            its.agree(cx);
            its.waits_for(cx, "gateway moved", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            assert_eq!(its.mock(cx).stop_requests(), [hidden]);
        },
    );
}

#[test]
fn a_refused_stop_explains_and_can_be_retried() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_refused_stop_explains_and_can_be_retried",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            let work = its.thread(cx, WORK);
            its.finish_all(cx);
            its.idle(cx).await;
            its.start(cx, WORK).await;
            its.mock(cx).fail_stop(Some("that thread is locked"));
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            its.agree(cx);
            its.waits_for(cx, "refusal explained", |shell, mock| {
                matches!(&shell.over, Some(Overlay::Dialog(dialog))
                    if dialog.confirmation.trouble.is_some())
                    && mock.move_requests().is_empty()
            })
            .await;
            assert!(its.is_open(cx));
            assert_eq!(
                its.trouble(cx).as_deref(),
                Some("Couldn't stop “Speed up invoice export queries”. That thread is locked.")
            );
            let shown = its.shown(cx).expect("still shown");
            assert!(!shown.stopping);
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, work);
            assert_eq!(its.dialog_button(cx).as_deref(), Some("Stop and move"));
            its.mock(cx).fail_stop(None);
            its.agree(cx);
            its.waits_for(cx, "gateway moved after retry", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            assert_eq!(its.mock(cx).stop_requests(), [work, work]);
        },
    );
}

#[test]
fn a_stop_while_offline_keeps_the_dialog_open_for_retry() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_stop_while_offline_keeps_the_dialog_open_for_retry",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            its.mock(cx).go_offline("disconnected");
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "lost connection explained", |cx| {
                let view = its.shell.read(cx);
                let trouble = match &view.over {
                    Some(Overlay::Dialog(dialog)) => dialog.confirmation.trouble.as_deref(),
                    _ => None,
                };
                (trouble == Some("Couldn't check the threads. Can't reach macbook.")
                    || view
                        .toasts
                        .has_toast_for_test("Couldn't move your gateway", "can't reach macbook"))
                .then_some(())
            })
            .await;
            assert!(its.is_open(cx), "a lost connection keeps the dialog");
            assert_eq!(
                its.trouble(cx).as_deref(),
                Some("Couldn't check the threads. Can't reach macbook.")
            );
            assert!(its.shown(cx).is_some_and(|shown| !shown.stopping));
            assert!(its.mock(cx).stop_requests().is_empty());
            assert!(its.mock(cx).move_requests().is_empty());
            its.mock(cx).go_online();
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            its.waits_for(cx, "gateway moved after retry", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            assert_eq!(its.mock(cx).stop_requests(), [work]);
        },
    );
}

#[test]
fn a_move_failing_after_stop_names_only_threads_that_stopped() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_move_failing_after_stop_names_only_threads_that_stopped",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            let gateway = its.start(cx, GATEWAY_WORK).await;
            its.mock(cx)
                .refuse_stop_after_finishing(work, "that thread was already stopped");
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            assert_eq!(its.shown(cx).expect("both shown").threads.len(), 2);
            its.agree(cx);
            its.waits_for(cx, "refusal explained", |shell, mock| {
                matches!(&shell.over, Some(Overlay::Dialog(dialog))
                    if dialog.confirmation.trouble.is_some())
                    && mock.move_requests().is_empty()
            })
            .await;
            let shown = its.shown(cx).expect("dialog stays open");
            assert!(!shown.stopping);
            assert!(shown.threads.is_empty(), "no blocker remains");
            assert_eq!(
                its.trouble(cx).as_deref(),
                Some(
                    "Couldn't stop “Speed up invoice export queries”. That thread was already stopped."
                )
            );
            assert_eq!(
                its.dialog_button(cx).as_deref(),
                Some("Make it the gateway")
            );
            its.mock(cx).fail_move(Some("the disk is full"));
            its.agree(cx);
            until(cx, "toast names only the stopped thread", |cx| {
                let view = its.shell.read(cx);
                let toast = view.toasts.has_toast_for_test(
                    "Stopped “Coalesce token refresh requests”, but couldn't move your gateway",
                    "the disk is full",
                );
                toast.then_some(())
            })
            .await;
            assert!(!its.is_open(cx));
            let mut stops = its.mock(cx).stop_requests();
            stops.sort();
            let mut expected = vec![gateway, work];
            expected.sort();
            assert_eq!(stops, expected);
            assert_eq!(its.mock(cx).move_requests(), [to]);
        },
    );
}

#[test]
fn clicks_and_enter_as_blockers_arrive_do_not_stop_them() {
    runs_in_a_window(
        "settings::devices::tests::moving::clicks_and_enter_as_blockers_arrive_do_not_stop_them",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.mock(cx)
                .delay_move_blockers(Some(Duration::from_millis(250)));
            its.open_move(cx, to, &name);
            draws(1, window, cx).await;
            assert!(its.shown(cx).is_none(), "blockers have not arrived");
            let old = its.button_at(cx, "Make it the gateway");
            its.blockers_loaded(cx).await;
            its.mock(cx).delay_move_blockers(None);
            its.hold_reading(cx);
            let controls = its.controls(cx);
            let new_bounds = controls
                .iter()
                .rev()
                .find(|(label, _)| label == "Stop and move")
                .expect("the stop button")
                .1;
            let at = if new_bounds.contains(&old) {
                old
            } else {
                new_bounds.center()
            };
            assert!(new_bounds.contains(&at));
            assert!(its.does(cx, |shell, _, _| {
                matches!(&shell.over, Some(Overlay::Dialog(dialog)) if dialog.confirmation.just_opened())
            }));

            its.click_at(cx, at, 1).await;
            assert!(its.is_open(cx));
            assert!(
                its.mock(cx).stop_requests().is_empty(),
                "a click aimed at the old button stops nothing"
            );
            its.press_enter(cx).await;
            assert!(its.mock(cx).stop_requests().is_empty());
            assert!(its.is_open(cx));
            its.double_click_at(cx, at).await;
            assert!(its.mock(cx).stop_requests().is_empty());
            assert!(its.is_open(cx));

            its.finish_reading(cx);
            its.click_at(cx, at, 1).await;
            its.waits_for(cx, "gateway moved", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            assert_eq!(its.mock(cx).stop_requests(), [work]);
        },
    );
}

#[test]
fn a_click_when_another_thread_starts_does_not_stop_it() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_click_when_another_thread_starts_does_not_stop_it",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let shown = its.shown(cx).expect("shown");
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, work);
            its.finish_reading(cx);
            let gateway = its.start(cx, GATEWAY_WORK).await;
            let revision = its.revision(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "the new blocker is shown", |cx| {
                let view = its.shell.read(cx);
                let Some(Overlay::Dialog(dialog)) = &view.over else {
                    return None;
                };
                let stop = dialog.stop_threads.as_ref()?;
                (stop.threads().len() == 2 && stop.notice.is_some() && !stop.is_stopping)
                    .then_some(())
            })
            .await;
            assert_ne!(
                its.revision(cx),
                revision,
                "the list change restarts the guard"
            );
            draws(2, window, cx).await;
            assert!(its.mock(cx).stop_requests().is_empty());
            assert_eq!(
                its.shown(cx).expect("both shown").notice.as_deref(),
                Some("Another thread started running.")
            );
            its.hold_reading(cx);
            let at = its.button_at(cx, "Stop and move");
            its.click_at(cx, at, 1).await;
            assert!(its.mock(cx).stop_requests().is_empty());
            assert!(its.is_open(cx));
            its.press_enter(cx).await;
            assert!(its.mock(cx).stop_requests().is_empty());
            its.double_click_at(cx, at).await;
            assert!(its.mock(cx).stop_requests().is_empty());
            its.finish_reading(cx);
            its.click_at(cx, at, 1).await;
            its.waits_for(cx, "gateway moved", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            let mut stops = its.mock(cx).stop_requests();
            stops.sort();
            let mut expected = vec![work, gateway];
            expected.sort();
            assert_eq!(stops, expected);
        },
    );
}

#[test]
fn a_stop_that_never_finishes_says_which_thread_and_allows_retry() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_stop_that_never_finishes_says_which_thread_and_allows_retry",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.mock(cx).ignore_stop(work);
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            its.hurry_stopping(cx, Duration::from_millis(20), Duration::from_millis(120));
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            its.waits_for(cx, "the wait gave up", |shell, mock| {
                matches!(&shell.over, Some(Overlay::Dialog(dialog))
                    if dialog.confirmation.trouble.as_deref()
                        == Some("“Speed up invoice export queries” hasn't stopped yet. Try again."))
                    && mock.move_requests().is_empty()
            })
            .await;
            assert!(its.is_open(cx));
            let shown = its.shown(cx).expect("still shown");
            assert!(!shown.stopping);
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, work);
            assert_eq!(its.dialog_button(cx).as_deref(), Some("Stop and move"));
            assert_eq!(its.mock(cx).stop_requests(), [work]);

            its.mock(cx).unignore_stop(work);
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            its.waits_for(cx, "gateway moved after retry", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            assert_eq!(its.mock(cx).stop_requests(), [work, work]);
        },
    );
}

#[test]
fn a_move_that_becomes_impossible_stops_nothing() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_move_that_becomes_impossible_stops_nothing",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.start(cx, WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let asked = its.mock(cx).blocker_requests().len();
            its.mock(cx).fail_move_blockers(Some("studio is offline"));
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "impossible move toasted", |cx| {
                let view = its.shell.read(cx);
                view.toasts
                    .has_toast_for_test("Couldn't move your gateway", "studio is offline")
                    .then_some(())
            })
            .await;
            assert!(!its.is_open(cx));
            assert!(its.mock(cx).stop_requests().is_empty());
            assert!(its.mock(cx).blocker_requests().len() > asked);
            assert!(its.mock(cx).move_requests().is_empty());
        },
    );
}

#[test]
fn an_impossible_move_at_the_start_says_why_and_stops_nothing() {
    runs_in_a_window(
        "settings::devices::tests::moving::an_impossible_move_at_the_start_says_why_and_stops_nothing",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.start(cx, WORK).await;
            its.mock(cx).fail_move_blockers(Some(
                "studio doesn't run the same meh as macbook. Update it first",
            ));
            its.open_move(cx, to, &name);
            until(cx, "impossible move toasted", |cx| {
                let view = its.shell.read(cx);
                view.toasts
                    .has_toast_for_test(
                        "Couldn't move your gateway",
                        "studio doesn't run the same meh as macbook. Update it first",
                    )
                    .then_some(())
            })
            .await;
            assert!(!its.is_open(cx));
            assert!(its.mock(cx).stop_requests().is_empty());
            assert!(its.mock(cx).move_requests().is_empty());
        },
    );
}

#[test]
fn accepted_stops_survive_a_failed_check_and_no_second_stop_is_sent() {
    runs_in_a_window(
        "settings::devices::tests::moving::accepted_stops_survive_a_failed_check_and_no_second_stop_is_sent",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            its.mock(cx)
                .fail_blocker_query_after_stop("the connection was lost");
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            its.waits_for(cx, "check failure explained", |shell, mock| {
                matches!(&shell.over, Some(Overlay::Dialog(dialog))
                    if dialog.confirmation.trouble.as_deref()
                        == Some("Couldn't check whether the threads stopped. The connection was lost."))
                    && mock.move_requests().is_empty()
            })
            .await;
            assert!(its.is_open(cx));
            let shown = its.shown(cx).expect("still shown");
            assert!(!shown.stopping);
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, work);
            assert_eq!(its.dialog_button(cx).as_deref(), Some("Stop and move"));
            assert_eq!(its.mock(cx).stop_requests(), [work]);

            its.mock(cx).go_offline("disconnected");
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "offline retry stays", |cx| {
                let view = its.shell.read(cx);
                let trouble = match &view.over {
                    Some(Overlay::Dialog(dialog)) => dialog.confirmation.trouble.as_deref(),
                    _ => None,
                };
                (trouble == Some("Couldn't check the threads. Can't reach macbook.")
                    || view
                        .toasts
                        .has_toast_for_test("Couldn't move your gateway", "can't reach macbook"))
                .then_some(())
            })
            .await;
            assert!(
                its.is_open(cx),
                "the accepted stop stays in the open dialog"
            );
            assert_eq!(
                its.trouble(cx).as_deref(),
                Some("Couldn't check the threads. Can't reach macbook.")
            );
            assert!(its.shown(cx).is_some_and(|shown| !shown.stopping));
            assert_eq!(its.mock(cx).stop_requests(), [work]);
            assert!(its.mock(cx).move_requests().is_empty());

            its.mock(cx).go_online();
            its.mock(cx).fail_move(Some("the disk is full"));
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "stopped thread named in toast", |cx| {
                let view = its.shell.read(cx);
                view.toasts
                    .has_toast_for_test(
                        "Stopped “Speed up invoice export queries”, but couldn't move your gateway",
                        "the disk is full",
                    )
                    .then_some(())
            })
            .await;
            assert!(!its.is_open(cx));
            assert_eq!(its.mock(cx).stop_requests(), [work]);
            assert_eq!(its.mock(cx).move_requests(), [to]);
        },
    );
}

#[test]
fn an_unverified_stop_is_reported_when_the_move_becomes_impossible() {
    runs_in_a_window(
        "settings::devices::tests::moving::an_unverified_stop_is_reported_when_the_move_becomes_impossible",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            its.mock(cx)
                .fail_blocker_query_after_stop("the connection was lost");
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            its.waits_for(cx, "check failure explained", |shell, _| {
                matches!(&shell.over, Some(Overlay::Dialog(dialog))
                    if dialog.confirmation.trouble.as_deref()
                        == Some("Couldn't check whether the threads stopped. The connection was lost."))
            })
            .await;
            its.mock(cx).fail_move_blockers(Some("studio is offline"));
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "impossible move reports the unverified stop", |cx| {
                let view = its.shell.read(cx);
                view.toasts
                    .has_toast_for_test(
                        "Asked “Speed up invoice export queries” to stop, but couldn't move your gateway",
                        "studio is offline",
                    )
                    .then_some(())
            })
            .await;
            assert!(!its.is_open(cx));
            assert_eq!(its.mock(cx).stop_requests(), [work]);
            assert!(its.mock(cx).move_requests().is_empty());
        },
    );
}

#[test]
fn replacing_the_dialog_ends_the_stop_wait() {
    runs_in_a_window(
        "settings::devices::tests::moving::replacing_the_dialog_ends_the_stop_wait",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.mock(cx).ignore_stop(work);
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let asked = its.mock(cx).blocker_requests().len();
            its.hurry_stopping(cx, Duration::from_millis(20), Duration::from_secs(5));
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "stopping checks again", |cx| {
                let mock = mock_of(cx);
                (mock.stop_requests() == [work] && mock.blocker_requests().len() >= asked + 2)
                    .then_some(())
            })
            .await;
            its.does(cx, |shell, window, cx| {
                shell.confirm("Something else", "", "OK", then(|_, _, _| {}), window, cx);
            });
            draws(2, window, cx).await;
            let queried = its.mock(cx).blocker_requests().len();
            its.wait(cx, Duration::from_millis(150)).await;
            assert_eq!(its.mock(cx).blocker_requests().len(), queried);
            assert!(its.mock(cx).move_requests().is_empty());
            assert_eq!(its.dialog_title(cx).as_deref(), Some("Something else"));
        },
    );
}

#[test]
fn a_late_refusal_leaves_a_newer_dialog_alone_and_toasts() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_late_refusal_leaves_a_newer_dialog_alone_and_toasts",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.open_move(cx, to, &name);
            its.asked_blockers(cx, to).await;
            assert!(its.shown(cx).is_none());
            its.mock(cx)
                .delay_move_gateway(Some(Duration::from_secs(2)));
            its.click(cx, "Make it the gateway").await;
            its.start(cx, WORK).await;
            its.does(cx, |shell, window, cx| {
                shell.confirm("Something else", "", "OK", then(|_, _, _| {}), window, cx);
            });
            draws(2, window, cx).await;
            until(cx, "late refusal toasted", |cx| {
                let view = its.shell.read(cx);
                view.toasts
                    .has_toast_for_test(
                        "Couldn't move your gateway",
                        "studio is running a thread. Wait for it to finish, or stop it",
                    )
                    .then_some(())
            })
            .await;
            its.mock(cx).delay_move_gateway(None);
            draws(2, window, cx).await;
            assert_eq!(its.dialog_title(cx).as_deref(), Some("Something else"));
            assert!(its.is_open(cx));
            assert!(its.mock(cx).stop_requests().is_empty());
        },
    );
}

#[test]
fn a_late_refusal_after_the_gateway_changes_toasts_without_reopening() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_late_refusal_after_the_gateway_changes_toasts_without_reopening",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.open_move(cx, to, &name);
            its.asked_blockers(cx, to).await;
            assert!(its.shown(cx).is_none());
            its.mock(cx)
                .delay_move_gateway(Some(Duration::from_secs(2)));
            its.click(cx, "Make it the gateway").await;
            its.start(cx, WORK).await;
            its.does(cx, |shell, _, cx| {
                shell.hub.update(cx, |hub, _| hub.board.link = None);
            });
            until(cx, "late refusal toasted", |cx| {
                let view = its.shell.read(cx);
                view.toasts
                    .has_toast_for_test(
                        "Couldn't move your gateway",
                        "studio is running a thread. Wait for it to finish, or stop it",
                    )
                    .then_some(())
            })
            .await;
            its.mock(cx).delay_move_gateway(None);
            draws(2, window, cx).await;
            assert!(!its.is_open(cx));
            assert!(its.mock(cx).stop_requests().is_empty());
        },
    );
}

#[test]
fn a_press_before_blockers_arrive_does_not_approve_the_new_list() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_press_before_blockers_arrive_does_not_approve_the_new_list",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.mock(cx)
                .delay_move_blockers(Some(Duration::from_millis(500)));
            its.open_move(cx, to, &name);
            let old = its.button_bounds(cx, "Make it the gateway");
            its.mouse_down(cx, old.center());
            its.blockers_loaded(cx).await;
            its.mock(cx).delay_move_blockers(None);
            let new = its.button_bounds(cx, "Stop and move");
            its.wait(cx, Duration::from_millis(650)).await;
            assert!(!its.does(cx, |shell, _, _| {
                matches!(&shell.over, Some(Overlay::Dialog(dialog)) if dialog.confirmation.just_opened())
            }));
            its.mouse_up_at(cx, new.center()).await;
            assert!(its.is_open(cx));
            assert!(
                its.mock(cx).stop_requests().is_empty(),
                "a release on the new button does not approve stopping the new list"
            );
            assert!(its.mock(cx).move_requests().is_empty());
            its.click_at(cx, new.center(), 1).await;
            its.waits_for(cx, "gateway moved", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            assert_eq!(its.mock(cx).stop_requests(), [work]);
        },
    );
}

#[test]
fn a_press_through_a_stop_recheck_refresh_does_not_approve_the_new_list() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_press_through_a_stop_recheck_refresh_does_not_approve_the_new_list",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            for at in 0..20 {
                its.mock(cx)
                    .add_hidden_blocker(ThreadId::made_at(900 + at), to);
            }
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            assert_eq!(its.shown(cx).expect("long list").threads.len(), 20);
            its.finish_reading(cx);
            its.start(cx, GATEWAY_WORK).await;
            let at = its.button_bounds(cx, "Stop and move").center();
            let attempts = its.mock(cx).blocker_attempts();
            its.mock(cx)
                .delay_move_blockers(Some(Duration::from_millis(600)));
            its.mouse_down(cx, at);
            its.mouse_up(cx, at);
            its.mouse_down(cx, at);
            until(cx, "the stop recheck started", |cx| {
                let mock = mock_of(cx);
                (mock.blocker_attempts() > attempts).then_some(())
            })
            .await;
            until(cx, "the added thread is shown", |cx| {
                let view = its.shell.read(cx);
                let Some(Overlay::Dialog(dialog)) = &view.over else {
                    return None;
                };
                let stop = dialog.stop_threads.as_ref()?;
                (stop.threads().len() == 21
                    && stop.notice.as_deref() == Some("Another thread started running.")
                    && !stop.is_stopping)
                    .then_some(())
            })
            .await;
            let new = its.button_bounds(cx, "Stop and move");
            assert!(
                new.contains(&at),
                "the button should stay put for a long list: {new:?} at {at:?}"
            );
            its.wait(cx, Duration::from_millis(650)).await;
            assert!(!its.does(cx, |shell, _, _| {
                matches!(&shell.over, Some(Overlay::Dialog(dialog)) if dialog.confirmation.just_opened())
            }));
            its.mouse_up_at(cx, at).await;
            assert!(its.is_open(cx));
            assert!(
                its.mock(cx).stop_requests().is_empty(),
                "releasing over the refreshed list stops nothing"
            );
            assert!(its.mock(cx).move_requests().is_empty());
            its.mock(cx).delay_move_blockers(None);
        },
    );
}

#[test]
fn cancelling_aborts_pending_blocker_reads() {
    runs_in_a_window(
        "settings::devices::tests::moving::cancelling_aborts_pending_blocker_reads",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.start(cx, WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let asked = its.mock(cx).blocker_requests().len();
            let attempts = its.mock(cx).blocker_attempts();
            let at = its.button_at(cx, "Stop and move");
            its.finish_reading(cx);
            its.mock(cx)
                .delay_move_blockers(Some(Duration::from_hours(1)));
            its.mouse_down(cx, at);
            its.mouse_up(cx, at);
            until(cx, "the pre-stop check started", |cx| {
                let mock = mock_of(cx);
                (mock.blocker_attempts() > attempts).then_some(())
            })
            .await;
            assert_eq!(its.mock(cx).delayed_requests(), 1);
            its.dismiss(cx);
            draws(2, window, cx).await;
            assert!(!its.is_open(cx));
            until(cx, "the read to end", |cx| {
                (mock_of(cx).delayed_requests() == 0).then_some(())
            })
            .await;
            assert_eq!(
                its.mock(cx).blocker_requests().len(),
                asked,
                "the cancelled blocker read never reaches the gateway"
            );
            assert!(its.mock(cx).stop_requests().is_empty());
            assert!(its.mock(cx).move_requests().is_empty());
        },
    );
}

#[test]
fn cancelling_aborts_all_pending_stops() {
    runs_in_a_window(
        "settings::devices::tests::moving::cancelling_aborts_all_pending_stops",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.start(cx, WORK).await;
            its.start(cx, GATEWAY_WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            assert_eq!(its.shown(cx).expect("both shown").threads.len(), 2);
            let attempts = its.mock(cx).stop_attempts();
            let at = its.button_at(cx, "Stop and move");
            its.finish_reading(cx);
            its.mock(cx).delay_stop(Some(Duration::from_hours(1)));
            its.mouse_down(cx, at);
            its.mouse_up(cx, at);
            until(cx, "both stops are pending", |cx| {
                let mock = mock_of(cx);
                (mock.stop_attempts() >= attempts + 2).then_some(())
            })
            .await;
            its.dismiss(cx);
            draws(2, window, cx).await;
            assert!(!its.is_open(cx));
            until(cx, "both stops to end", |cx| {
                (mock_of(cx).delayed_requests() == 0).then_some(())
            })
            .await;
            assert!(
                its.mock(cx).stop_requests().is_empty(),
                "neither pending stop goes out after Cancel"
            );
            assert!(its.mock(cx).move_requests().is_empty());
        },
    );
}

#[test]
fn a_cancelled_dialog_ignores_its_first_blocker_check() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_cancelled_dialog_ignores_its_first_blocker_check",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.mock(cx).fail_next_move_blockers("that isn't allowed");
            its.mock(cx)
                .delay_move_blockers(Some(Duration::from_millis(300)));
            its.open_move(cx, to, &name);
            draws(1, window, cx).await;
            assert!(its.is_open(cx));
            its.dismiss(cx);
            draws(2, window, cx).await;
            assert!(!its.is_open(cx));
            its.wait(cx, Duration::from_millis(400)).await;
            assert!(
                !its.mock(cx).move_requests().iter().any(|_| true),
                "nothing moved"
            );
            let toasted = its.does(cx, |shell, _, _| {
                shell
                    .toasts
                    .has_toast_for_test("Couldn't move your gateway", "that isn't allowed")
            });
            assert!(!toasted, "a cancelled dialog does not speak up later");
        },
    );
}

#[test]
fn a_finished_move_ignores_its_first_blocker_check() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_finished_move_ignores_its_first_blocker_check",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.mock(cx).fail_next_move_blockers("that isn't allowed");
            its.mock(cx)
                .delay_move_blockers(Some(Duration::from_millis(500)));
            its.open_move(cx, to, &name);
            draws(1, window, cx).await;
            its.click(cx, "Make it the gateway").await;
            its.waits_for(cx, "move requested", |_, mock| mock.move_requests() == [to])
                .await;
            its.wait(cx, Duration::from_millis(600)).await;
            assert!(!its.is_open(cx));
            let toasted = its.does(cx, |shell, _, _| {
                shell
                    .toasts
                    .has_toast_for_test("Couldn't move your gateway", "that isn't allowed")
            });
            assert!(
                !toasted,
                "the finished move does not warn about the old check"
            );
            assert!(its.mock(cx).stop_requests().is_empty());
        },
    );
}

#[test]
fn a_returning_thread_still_needs_a_new_click_and_stays_in_the_stopped_record() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_returning_thread_still_needs_a_new_click_and_stays_in_the_stopped_record",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            let gateway = its.start(cx, GATEWAY_WORK).await;
            its.mock(cx).refuse_stop(gateway, "that thread is locked");
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            assert_eq!(its.shown(cx).expect("both shown").threads.len(), 2);
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            its.waits_for(cx, "partial stop explained", |shell, mock| {
                matches!(&shell.over, Some(Overlay::Dialog(dialog))
                    if dialog.confirmation.trouble.as_deref()
                        == Some("Couldn't stop “Coalesce token refresh requests”. That thread is locked."))
                    && mock.move_requests().is_empty()
            })
            .await;
            let shown = its.shown(cx).expect("dialog stays open");
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, gateway);

            its.start(cx, WORK).await;
            its.mock(cx).allow_stop(gateway);
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "returning thread shown again", |cx| {
                let view = its.shell.read(cx);
                let Some(Overlay::Dialog(dialog)) = &view.over else {
                    return None;
                };
                let stop = dialog.stop_threads.as_ref()?;
                (stop.threads().len() == 2
                    && stop.notice.as_deref() == Some("Another thread started running.")
                    && !stop.is_stopping)
                    .then_some(())
            })
            .await;
            draws(2, window, cx).await;
            assert_eq!(
                its.mock(cx).stop_requests().len(),
                2,
                "the returning thread was shown but not stopped by that click"
            );

            its.mock(cx).finish_turn(work);
            its.mock(cx).fail_move(Some("the disk is full"));
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            its.waits_for(cx, "move failed after stopping both", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
            let toasted = its.does(cx, |shell, _, _| {
                shell.toasts.has_toast_for_test(
                    "Stopped 2 threads, but couldn't move your gateway",
                    "the disk is full",
                )
            });
            assert!(
                toasted,
                "the thread stopped earlier is still named after it returned"
            );
        },
    );
}

#[test]
fn a_lost_connection_when_the_dialog_opens_keeps_it_open_for_retry() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_lost_connection_when_the_dialog_opens_keeps_it_open_for_retry",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            its.mock(cx).go_offline("disconnected");
            its.open_move(cx, to, &name);
            until(cx, "lost connection explained", |cx| {
                let view = its.shell.read(cx);
                let trouble = match &view.over {
                    Some(Overlay::Dialog(dialog)) => dialog.confirmation.trouble.as_deref(),
                    _ => None,
                };
                let toasted = view
                    .toasts
                    .has_toast_for_test("Couldn't move your gateway", "can't reach macbook");
                (trouble == Some("Couldn't check the threads. Can't reach macbook.") || toasted)
                    .then_some(())
            })
            .await;
            assert!(its.is_open(cx), "a lost connection keeps the dialog");
            assert_eq!(
                its.trouble(cx).as_deref(),
                Some("Couldn't check the threads. Can't reach macbook.")
            );
            assert!(its.mock(cx).stop_requests().is_empty());
            assert!(its.mock(cx).move_requests().is_empty());
            its.mock(cx).go_online();
            its.click(cx, "Make it the gateway").await;
            its.waits_for(cx, "move retried", |shell, mock| {
                shell.over.is_none() && mock.move_requests() == [to]
            })
            .await;
        },
    );
}

#[test]
fn a_failed_check_keeps_the_list_worded_as_last_known() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_failed_check_keeps_the_list_worded_as_last_known",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.open_move(cx, to, &name);
            its.blockers_loaded(cx).await;
            let shown = its.shown(cx).expect("running thread shown");
            assert_eq!(shown.threads[0].thread, work);
            assert_eq!(shown.heading.as_deref(), Some("A thread is still running."));

            its.mock(cx).go_offline("disconnected");
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "failed check keeps the dialog", |cx| {
                let view = its.shell.read(cx);
                matches!(&view.over, Some(Overlay::Dialog(dialog))
                    if dialog.confirmation.trouble.as_deref()
                        == Some("Couldn't check the threads. Can't reach macbook.")
                        && dialog.stop_threads.as_ref().is_some_and(|stop| !stop.is_stopping))
                .then_some(())
            })
            .await;
            let shown = its.shown(cx).expect("old list kept");
            assert_eq!(shown.threads.len(), 1);
            assert_eq!(shown.threads[0].thread, work, "IDs stay for the next check");
            assert_eq!(
                shown.heading.as_deref(),
                Some("1 thread was running at the last check.")
            );

            its.mock(cx).go_online();
            let second = its.start(cx, GATEWAY_WORK).await;
            its.finish_reading(cx);
            its.click(cx, "Stop and move").await;
            until(cx, "a successful check lists both as current", |cx| {
                let view = its.shell.read(cx);
                let Some(Overlay::Dialog(dialog)) = &view.over else {
                    return None;
                };
                let stop = dialog.stop_threads.as_ref()?;
                (stop.threads().len() == 2 && stop.notice.is_some() && !stop.is_stopping)
                    .then_some(())
            })
            .await;
            let shown = its.shown(cx).expect("both threads shown");
            assert_eq!(
                shown.heading.as_deref(),
                Some("2 threads are still running.")
            );
            let mut ids: Vec<_> = shown.threads.iter().map(|listed| listed.thread).collect();
            ids.sort();
            let mut expected = vec![work, second];
            expected.sort();
            assert_eq!(ids, expected);
            assert!(
                its.mock(cx).stop_requests().is_empty(),
                "a new thread is shown, not stopped"
            );
        },
    );
}

#[test]
fn a_started_notice_needs_an_earlier_successful_check() {
    runs_in_a_window(
        "settings::devices::tests::moving::a_started_notice_needs_an_earlier_successful_check",
        Scenario::default(),
        async |shell, window, cx| {
            let its = Its { shell, window };
            let (to, name) = its.target(cx);
            its.listener(cx);
            its.finish_all(cx);
            its.idle(cx).await;
            let work = its.start(cx, WORK).await;
            its.mock(cx).go_offline("disconnected");
            its.open_move(cx, to, &name);
            until(cx, "failed first check keeps the dialog", |cx| {
                let view = its.shell.read(cx);
                matches!(&view.over, Some(Overlay::Dialog(dialog))
                    if dialog.confirmation.trouble.as_deref()
                        == Some("Couldn't check the threads. Can't reach macbook."))
                .then_some(())
            })
            .await;
            assert!(its.shown(cx).is_none(), "no blocker list yet");

            its.mock(cx).go_online();
            its.finish_reading(cx);
            its.click(cx, "Make it the gateway").await;
            until(cx, "the running thread is listed", |cx| {
                let view = its.shell.read(cx);
                let Some(Overlay::Dialog(dialog)) = &view.over else {
                    return None;
                };
                let stop = dialog.stop_threads.as_ref()?;
                (stop.threads().len() == 1 && !stop.is_stopping).then_some(())
            })
            .await;
            draws(2, window, cx).await;
            let shown = its.shown(cx).expect("listed after refusal");
            assert_eq!(shown.threads[0].thread, work);
            assert_eq!(
                shown.notice, None,
                "the first check never succeeded, so the thread did not start since"
            );
            assert_eq!(shown.heading.as_deref(), Some("A thread is still running."));
            assert!(its.mock(cx).stop_requests().is_empty());
        },
    );
}

#[test]
fn started_notice_uses_the_chosen_words() {
    assert_eq!(
        crate::overlays::stop_threads::started_notice(1),
        "Another thread started running."
    );
    assert_eq!(
        crate::overlays::stop_threads::started_notice(2),
        "2 more threads started running."
    );
}
