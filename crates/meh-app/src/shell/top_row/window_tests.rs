use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    shell::{At, Shell},
    tab_drag::{DragFrom, DragScope, DropTarget},
    titlebar,
    ui_inspector::CONTROLS,
};
use gpui_kit::*;
use meh_client::{
    cards::CardId,
    tabs::{Key, Pane, SplitOpen, Tab, Tabs, root_of},
};
use meh_client_mock::Scenario;
use meh_link::api::threads::ArchiveThread;
use meh_proto::id::{MessageId, ThreadId};
use serde_json::Value;
use std::prelude::v1::test;

const NAME: &str = "shell::top_row::window_tests";

type Control = (String, [Bounds<Pixels>; 2]);

struct Row {
    shell: Entity<Shell>,
    window: AnyWindowHandle,
}

impl Row {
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

    async fn with_a_subthread(&self, cx: &mut AsyncApp) -> (ThreadId, ThreadId) {
        let shell = self.shell.clone();
        let (root, sub) = until(cx, "a thread with a subthread", |cx| {
            let index = &shell.read(cx).hub.read(cx).index;
            let mut threads = index.threads.iter();
            let (&sub, _) = threads.find(|(_, its)| its.summary.parent.is_some())?;
            Some((root_of(index, sub), sub))
        })
        .await;
        self.does(cx, |shell, window, cx| {
            shell.go(At::Thread(sub), window, cx);
            shell.go_to_conversation(root, window, cx);
        });
        (root, sub)
    }

    async fn resizes(&self, width: f32, cx: &mut AsyncApp) {
        self.does(cx, |_, window, _| {
            window.resize(size(px(width), px(640.)));
        });
        draws(1, self.window, cx).await;
    }

    fn controls(&self, cx: &mut AsyncApp) -> Vec<Control> {
        let drawn = self.window.update(cx, |_, window, cx| {
            CONTROLS.with_borrow_mut(Vec::clear);
            window.refresh();
            window.draw(cx).clear(cx);
            CONTROLS.with_borrow(Clone::clone)
        });
        let all = drawn.unwrap().into_iter();
        all.filter(|(name, _)| !["Minimize", "Maximize", "Close"].contains(&name.as_ref()))
            .map(|(name, bounds)| (name.to_string(), bounds))
            .collect()
    }
}

fn contains(outer: &Bounds<Pixels>, inner: &Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    outer.left() <= inner.left() + slack && outer.right() + slack >= inner.right()
}

fn faults(controls: &[Control], width: f32) -> Vec<String> {
    let mut faults = vec![];
    for (at, (name, [whole, mask])) in controls.iter().enumerate() {
        if !contains(mask, whole) || whole.right() > px(width) || whole.size.width < px(18.) {
            faults.push(format!("{name:?} is cut off: {whole:?} in {mask:?}"));
        }
        for (other, [beside, _]) in &controls[at + 1..] {
            let shared = whole.right().min(beside.right()) - whole.left().max(beside.left());
            if shared > px(0.5) && !contains(whole, beside) && !contains(beside, whole) {
                faults.push(format!("{name:?} covers {other:?}"));
            }
        }
    }
    faults
}

async fn checks_every_width(row: &Row, its: &str, cx: &mut AsyncApp) -> Vec<String> {
    let mut all = vec![];
    for at in 0..8 {
        let (is_hidden, is_expanded) = (at & 1 > 0, at & 2 > 0);
        let has_buttons = at & 4 > 0;
        titlebar::DRAWS_BUTTONS.set(has_buttons);
        let edge = if has_buttons {
            titlebar::room_width(true, 0.)
        } else {
            0.
        };
        for width in [1400., 1100., 1000., 900., 805., 716., 700., 620., 560.] {
            row.resizes(width, cx).await;
            let (narrow, is_alone, tabs) = row.does(cx, |shell, window, cx| {
                if shell.is_sidebar_hidden(window) != is_hidden {
                    shell.turn_sidebar(window, cx);
                }
                match is_expanded {
                    true => shell.expand_split(window, cx),
                    false => shell.restore_split(window, cx),
                }
                let tabs = shell.side.tabs.all();
                let tabs: Vec<_> = tabs.map(|tab| shell.tab_title(tab, cx)).collect();
                (
                    shell.is_narrow_workspace(window),
                    shell.is_conversation_covered(window),
                    tabs,
                )
            });
            let everything = row.controls(cx);
            let is_in_row = |its: &Control| its.1[0].bottom() <= px(titlebar::HEADER);
            let controls: Vec<_> = everything
                .iter()
                .filter(|its| is_in_row(its))
                .cloned()
                .collect();
            let what = format!(
                "{width} {its} hidden={is_hidden} expanded={is_expanded} buttons={has_buttons} narrow={narrow}"
            );
            let has = |part: &str| controls.iter().any(|(name, _)| name.contains(part));
            let is_crowded = has_buttons && width < 760. && !is_hidden;
            let has_more = has(" more") || has("need");
            let mut lost = vec![];
            if !has_more && tabs.iter().any(|tab| !has(tab)) {
                lost.push("its tabs");
            }
            if (its == "subthread" || is_alone) && !is_crowded && !has("Close ") {
                lost.push("a way to close the tab");
            }
            if !is_alone && !controls.iter().any(|(name, _)| name == "More") {
                lost.push("the thread's menu");
            }
            let is_below = |its: &Control| its.1[0].bottom() <= px(titlebar::HEADER + 48.);
            let near = || everything.iter().filter(|its| is_below(its));
            let is_named = near().any(|(name, _)| name.contains("pull request"));
            if its.starts_with("thread") && !is_alone && !is_named {
                lost.push("its pull request");
            }
            if !narrow && !has("the right pane") {
                lost.push("the right pane's button");
            }
            let names = || controls.iter().map(|(name, _)| name).collect::<Vec<_>>();
            all.extend(
                lost.iter()
                    .map(|lost| format!("{what}: lost {lost} in {:?}", names())),
            );
            let found = faults(&controls, width - edge).into_iter();
            all.extend(found.map(|fault| format!("{what}: {fault}")));
        }
    }
    all
}

fn opens_tools(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    for tool in ["files", "changes", "terminal"] {
        shell.open_tool(tool, Value::Null, window, cx);
    }
}

#[test]
fn nothing_in_the_row_is_cut_off_or_covered_at_any_width() {
    let name = format!("{NAME}::nothing_in_the_row_is_cut_off_or_covered_at_any_width");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, sub) = row.with_a_subthread(cx).await;
        let mut all = vec![];
        for (its, thread) in [("thread", root), ("subthread", sub)] {
            row.does(cx, |shell, window, cx| {
                shell.go_to_conversation(thread, window, cx);
                opens_tools(shell, window, cx);
            });
            all.extend(checks_every_width(&row, its, cx).await);
        }
        assert!(all.is_empty(), "{}", all.join("\n"));
    });
}

#[test]
fn tabs_in_both_panes_fit_at_every_width() {
    let name = format!("{NAME}::tabs_in_both_panes_fit_at_every_width");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, _) = row.with_a_subthread(cx).await;
        let changes = Key::Tool("changes".to_owned());
        let files = Key::Tool("files".to_owned());
        row.does(cx, |shell, window, cx| {
            shell.go_to_conversation(root, window, cx);
            opens_tools(shell, window, cx);
            shell.move_tab(&files, Pane::Main, window, cx);
            shell.move_tab(&changes, Pane::Main, window, cx);
            shell.show_conversation(window, cx);
        });
        let mut all = checks_every_width(&row, "thread beside its tabs", cx).await;
        row.resizes(1400., cx).await;
        row.does(cx, |shell, window, cx| {
            shell.restore_split(window, cx);
            shell.select_tab(&changes, window, cx);
            assert!(shell.is_on_main_tab(window));
        });
        for width in [1400., 1100., 900., 805., 716., 700., 560.] {
            row.resizes(width, cx).await;
            let controls = row.controls(cx).into_iter();
            let in_row = controls.filter(|its| its.1[0].bottom() <= px(titlebar::HEADER));
            let found = faults(&in_row.collect::<Vec<_>>(), width).into_iter();
            all.extend(found.map(|fault| format!("{width} on a tab: {fault}")));
        }
        assert!(all.is_empty(), "{}", all.join("\n"));
    });
}

#[test]
fn a_tab_moves_between_the_panes_and_both_stay_in_sight() {
    let name = format!("{NAME}::a_tab_moves_between_the_panes_and_both_stay_in_sight");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, _) = row.with_a_subthread(cx).await;
        row.resizes(1300., cx).await;
        let changes = Key::Tool("changes".to_owned());
        let files = Key::Tool("files".to_owned());
        row.does(cx, |shell, window, cx| {
            shell.go_to_conversation(root, window, cx);
            shell.open_tool("files", Value::Null, window, cx);
            shell.open_tool("changes", Value::Null, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            let drags = |shell: &Shell, pane, window: &Window, cx: &App| {
                let (tab, from) = match pane {
                    Pane::Main => (shell.side.tabs.main_active(), DragFrom::MainTab),
                    Pane::Split => (shell.side.tabs.split_active(), DragFrom::SplitTab),
                };
                let tab = tab.unwrap().clone();
                let drag = shell.make_dragged_tab(tab, from, None, None, window, cx);
                drag.expect("a tab can be dragged")
            };
            let drag = drags(shell, Pane::Split, window, cx);
            assert!(!shell.is_drop_target_valid(&drag, DropTarget::Side, window, cx));
            shell.apply_tab_drop(&drag, DropTarget::Main, window, cx);
            assert_eq!(shell.shown_keys(window), [&changes, &files]);
            assert!(shell.is_conversation_covered(window));

            let drag = drags(shell, Pane::Main, window, cx);
            assert!(!shell.is_drop_target_valid(&drag, DropTarget::Main, window, cx));
            shell.apply_tab_drop(&drag, DropTarget::SplitBar(0), window, cx);
            let order = shell.side.tabs.split.iter().map(|tab| &tab.key);
            assert_eq!(order.collect::<Vec<_>>(), [&changes, &files]);
            assert!(!shell.is_conversation_covered(window));

            let drag = drags(shell, Pane::Split, window, cx);
            shell.apply_tab_drop(&drag, DropTarget::MainBar(0), window, cx);
            shell.select_tab(&files, window, cx);
            assert!(shell.close_active_tab(window, cx));
            assert!(!shell.side.tabs.has_tab(&files), "the pane used last");
            assert!(!shell.is_right_pane_visible(window));
            assert_eq!(shell.shown_keys(window), [&changes]);
            assert!(shell.close_active_tab(window, cx));
            assert!(!shell.is_conversation_covered(window), "the thread is back");
        });
    });
}

#[test]
fn a_tab_dropped_past_the_middle_of_another_lands_after_it() {
    let name = format!("{NAME}::a_tab_dropped_past_the_middle_of_another_lands_after_it");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, _) = row.with_a_subthread(cx).await;
        row.resizes(1500., cx).await;
        let files = Key::Tool("files".to_owned());
        row.does(cx, |shell, window, cx| {
            shell.go_to_conversation(root, window, cx);
            shell.open_tool("files", Value::Null, window, cx);
            shell.move_tab(&files, Pane::Main, window, cx);
            if !shell.is_right_pane_visible(window) {
                shell.toggle_right_pane(window, cx);
            }
            let split = shell.side.tabs.split.iter().map(|tab| &tab.key);
            assert_eq!(split.collect::<Vec<_>>(), [&Key::Overview]);
        });
        draws(2, window, cx).await;
        let places = row.does(cx, |shell, _, _| shell.tab_drag_rects.borrow().clone());
        let place = |from: DragScope| places.iter().find(|its| its.0 == from).unwrap().2;
        let start = place(DragScope::Main(root)).center();
        let overview = place(DragScope::Split(root));
        let gets = |cx: &mut AsyncApp, input: PlatformInput| {
            let got = window.update(cx, |_, window, cx| window.dispatch_event(input, cx));
            got.unwrap();
        };
        gets(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: start,
                click_count: 1,
                ..Default::default()
            }),
        );
        let past_it = point(overview.center().x + px(8.), overview.center().y);
        for position in [
            start + point(px(12.), px(0.)),
            overview.origin,
            past_it,
            past_it,
        ] {
            gets(
                cx,
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }),
            );
            draws(1, window, cx).await;
        }
        gets(
            cx,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: past_it,
                click_count: 1,
                ..Default::default()
            }),
        );
        row.does(cx, |shell, _, _| {
            let split = shell.side.tabs.split.iter().map(|tab| &tab.key);
            assert_eq!(split.collect::<Vec<_>>(), [&Key::Overview, &files]);
        });
    });
}

#[test]
fn the_right_panes_button_never_moves() {
    let name = format!("{NAME}::the_right_panes_button_never_moves");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, _) = row.with_a_subthread(cx).await;
        row.resizes(1500., cx).await;
        row.does(cx, |shell, window, cx| {
            shell.go_to_conversation(root, window, cx)
        });
        let place = |cx: &mut AsyncApp| {
            let mut controls = row.controls(cx).into_iter();
            let its = controls.find(|(name, _)| name.contains("the right pane"));
            let (name, [bounds, _]) = its.expect("the button");
            (name.starts_with("Hide"), bounds)
        };
        let overview =
            |shell: &Shell, window: &Window| shell.shown_split_key(window) == Some(&Key::Overview);
        let (is_open, first) = place(cx);
        assert!(is_open, "a wide window starts with Overview");
        row.does(cx, |shell, window, cx| {
            assert!(overview(shell, window));
            shell.toggle_right_pane(window, cx);
        });
        assert_eq!(place(cx), (false, first));
        row.does(cx, |shell, window, cx| {
            assert!(!shell.side.tabs.has_split(), "it stays closed");
            shell.toggle_right_pane(window, cx);
            assert!(overview(shell, window));
            shell.open_tool("files", Value::Null, window, cx);
        });
        assert_eq!(place(cx), (true, first));
        row.does(cx, |shell, window, cx| shell.expand_split(window, cx));
        assert_eq!(place(cx), (true, first));
    });
}

#[test]
fn a_tab_on_the_left_is_used_like_one_on_the_right() {
    let name = format!("{NAME}::a_tab_on_the_left_is_used_like_one_on_the_right");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, subthread) = row.with_a_subthread(cx).await;
        row.resizes(1100., cx).await;
        let files = Key::Tool("files".to_owned());
        let changes = Key::Tool("changes".to_owned());
        row.does(cx, |shell, window, cx| {
            shell.go_to_conversation(root, window, cx);
            shell.open_tool("files", Value::Null, window, cx);
            shell.move_tab(&files, Pane::Main, window, cx);
            shell.open_tool("changes", Value::Null, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(shell.active_key(window), Some(&changes));
            let composer = shell.composer.bounds.get().expect("the message box");
            shell.note_used_pane(composer.center(), window);
            assert_eq!(shell.active_key(window), Some(&changes), "sending keeps it");
            shell.note_used_pane(point(px(4.), px(400.)), window);
            assert_eq!(
                shell.active_key(window),
                Some(&changes),
                "so does the sidebar"
            );
            shell.note_used_pane(point(composer.left(), px(300.)), window);
            assert_eq!(shell.active_key(window), Some(&files));

            shell.go(At::New(None), window, cx);
            shell.go(At::Thread(root), window, cx);
            assert_eq!(shell.active_key(window), Some(&files), "back on the thread");

            shell.toggle_expanded(window, cx);
            assert!(!shell.is_right_pane_visible(window));
            assert_eq!(shell.shown_keys(window), [&files]);
            let opened = Tab::new(Key::Overview, "Overview", "layout-grid");
            shell.open_auto_split_tab(opened, SplitOpen::Pinned, window, cx);
            assert_eq!(
                shell.shown_keys(window),
                [&files],
                "nothing opens beside it"
            );
            shell.toggle_expanded(window, cx);
            assert_eq!(shell.shown_keys(window), [&files, &changes]);

            shell.select_tab(&changes, window, cx);
            shell.show_conversation(window, cx);
            shell.expand_split(window, cx);
        });
        let steps = |cx: &mut AsyncApp| {
            row.does(cx, |shell, window, cx| {
                shell.step_tab(true, window, cx);
                let thread = shell.at.thread();
                let is_covered = shell.is_conversation_covered(window);
                let shown = || shell.shown_keys(window).first().copied().cloned();
                (thread, is_covered.then(shown).flatten())
            })
        };
        let mut seen = vec![];
        for _ in 0..8 {
            seen.push(steps(cx));
            draws(1, window, cx).await;
        }
        let round = [
            (Some(subthread), None),
            (Some(root), None),
            (Some(root), Some(files.clone())),
            (Some(root), Some(changes.clone())),
        ];
        assert_eq!(seen, [round.clone(), round].concat());

        row.does(cx, |shell, window, cx| {
            shell.go_to_conversation(subthread, window, cx);
            shell.open_split_tab(Tab::overview(), SplitOpen::Pinned, window, cx);
            shell.expand_split(window, cx);
            shell.step_tab(true, window, cx);
        });
        draws(1, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(shell.at, At::Thread(root));
            shell.step_tab(false, window, cx);
            assert_eq!(shell.at, At::Thread(subthread));
            assert!(
                shell.is_split_expanded(),
                "another thread's tab is a stop too"
            );
            assert_eq!(shell.shown_keys(window), [&Key::Overview]);
        });
    });
}

#[test]
fn overview_moves_closes_and_overflows_like_any_tab() {
    let name = format!("{NAME}::overview_moves_closes_and_overflows_like_any_tab");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, subthread) = row.with_a_subthread(cx).await;
        let files = Key::Tool("files".to_owned());
        row.resizes(1100., cx).await;
        row.does(cx, |shell, window, cx| {
            shell.go_to_conversation(subthread, window, cx);
            shell.open_tool("files", Value::Null, window, cx);
            shell.close_tab(&files, window, cx);
            assert!(!shell.is_right_pane_visible(window));
        });
        row.resizes(1900., cx).await;
        row.does(cx, |shell, window, cx| {
            shell.go_to_conversation(root, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(
                shell.shown_keys(window),
                [&Key::Overview],
                "nobody closed it"
            );
            shell.move_tab(&Key::Overview, Pane::Main, window, cx);
            shell.show_conversation(window, cx);
            shell.toggle_right_pane(window, cx);
            assert!(!shell.is_conversation_covered(window));
            assert_eq!(shell.shown_split_key(window), Some(&Key::Overview));
            shell.move_tab(&Key::Overview, Pane::Main, window, cx);
            shell.close_tab(&Key::Overview, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert!(shell.shown_keys(window).is_empty(), "it stays closed");
            shell.open_right_pane(window, cx);
            opens_tools(shell, window, cx);
        });
        let has =
            |name: &str, cx: &mut AsyncApp| row.controls(cx).iter().any(|(its, _)| its == name);
        for width in [1900., 1100., 805., 700.] {
            row.resizes(width, cx).await;
            draws(2, window, cx).await;
            assert!(has("Overview", cx), "a tab or its button at {width}");
        }
    });
}

#[test]
fn a_spaces_row_fits_at_every_width() {
    let name = format!("{NAME}::a_spaces_row_fits_at_every_width");
    runs_in_a_window(&name, Scenario::Spaces, async |shell, window, cx| {
        let row = Row { shell, window };
        row.does(cx, |shell, window, cx| {
            let index = &shell.hub.read(cx).index;
            let launch = index.spaces.values().find(|its| its.name == "Launch");
            let thread = launch.unwrap().thread_id;
            shell.go_to_conversation(thread, window, cx);
            opens_tools(shell, window, cx);
        });
        let all = checks_every_width(&row, "space", cx).await;
        assert!(all.is_empty(), "{}", all.join("\n"));
    });
}

#[test]
fn an_expanded_tab_keeps_its_place_when_stepping_and_dropping() {
    let name = format!("{NAME}::an_expanded_tab_keeps_its_place_when_stepping_and_dropping");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, sub) = row.with_a_subthread(cx).await;
        row.resizes(1300., cx).await;
        let files = Key::Tool("files".to_owned());
        let changes = Key::Tool("changes".to_owned());
        row.does(cx, |shell, window, cx| {
            shell.open_tool("files", Value::Null, window, cx);
            shell.open_tool("changes", Value::Null, window, cx);
            shell.expand_split(window, cx);
            let is_at = |shell: &Shell, thread, key: Option<&Key>| {
                assert_eq!(shell.at, At::Thread(thread));
                assert_eq!(shell.is_split_expanded(), key.is_some());
                if key.is_some() {
                    assert_eq!(shell.side.tabs.split_active_key(), key);
                }
            };
            shell.step_tab(false, window, cx);
            is_at(shell, root, Some(&files));
            shell.step_tab(false, window, cx);
            is_at(shell, root, None);
            assert!(shell.is_right_pane_visible(window));
            shell.step_tab(true, window, cx);
            is_at(shell, root, Some(&files));
            shell.step_tab(true, window, cx);
            is_at(shell, root, Some(&changes));
            shell.step_tab(false, window, cx);
            is_at(shell, root, Some(&files));
            shell.step_tab(false, window, cx);
            is_at(shell, root, None);
            shell.step_tab(false, window, cx);
            is_at(shell, sub, None);
            shell.step_tab(false, window, cx);
            is_at(shell, root, Some(&changes));
            shell.step_tab(true, window, cx);
            is_at(shell, sub, None);
            shell.step_tab(true, window, cx);
            is_at(shell, root, None);
            shell.step_tab(true, window, cx);
            is_at(shell, root, Some(&files));
            shell.show_conversation(window, cx);
            shell.step_tab(true, window, cx);
            is_at(shell, sub, None);
            shell.step_tab(true, window, cx);
            is_at(shell, root, None);

            shell.select_tab(&files, window, cx);
            shell.expand_split(window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            let tab = shell.side.tabs.split_active().unwrap().clone();
            let drag = shell.make_dragged_tab(tab, DragFrom::SplitTab, None, None, window, cx);
            let drag = drag.expect("a tab can be dragged");
            assert!(shell.is_drop_target_valid(&drag, DropTarget::Side, window, cx));
            shell.apply_tab_drop(&drag, DropTarget::Side, window, cx);
            assert!(shell.is_right_pane_visible(window));
            assert_eq!(shell.side.tabs.split_active_key(), Some(&files));
            assert!(!shell.is_drop_target_valid(&drag, DropTarget::Side, window, cx));
        });
    });
}

#[test]
fn the_message_box_folds_only_over_a_tab_and_opens_to_write() {
    let name = format!("{NAME}::the_message_box_folds_only_over_a_tab_and_opens_to_write");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, _) = row.with_a_subthread(cx).await;
        row.resizes(1400., cx).await;
        let files = Key::Tool("files".to_owned());
        let height = |shell: &Shell| shell.composer.bounds.get().unwrap().size.height;
        row.does(cx, |shell, window, cx| {
            shell.open_tool("files", Value::Null, window, cx);
            shell.move_tab(&files, Pane::Main, window, cx);
            assert!(shell.is_conversation_covered(window));
        });
        draws(2, window, cx).await;
        let whole = row.does(cx, |shell, window, cx| {
            let whole = height(shell);
            shell.fold_composer(window, cx);
            assert!(!shell.composer.is_focused(window, cx), "it can't be seen");
            let of = meh_client::drafts::Of::Thread(root);
            let to = serde_json::from_value(serde_json::json!({
                "to": {"is": "message", "id": MessageId::made_at(1), "seq": 1}, "excerpt": "So",
            }));
            shell
                .hub
                .update(cx, |hub, cx| hub.set_reply_to(&of, Some(to.unwrap()), cx));
            shell.escape("window", window, cx);
            let kept = shell.hub.read(cx).drafts().reply_to(&of).is_some();
            assert!(kept, "Escape clears only what can be seen");
            shell
                .hub
                .update(cx, |hub, cx| hub.set_reply_to(&of, None, cx));
            whole
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert!(height(shell) < whole);
            shell.show_conversation(window, cx);
            assert!(!shell.is_composer_folded(Pane::Main, window));
            assert!(shell.composer.is_focused(window, cx), "nothing folds here");
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(height(shell), whole);
            shell.select_tab(&files, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert!(shell.is_composer_folded(Pane::Main, window), "until opened");
            shell.append_to_composer(Pane::Main, "notes.md", window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(shell.at, At::Thread(root));
            assert!(!shell.is_composer_folded(Pane::Main, window));
            assert!(shell.composer.is_focused(window, cx));
            assert!(!shell.kept.composer_folded, "and it stays open");
        });
    });
}

#[test]
fn a_subthread_beside_its_parent_has_its_own_message_box() {
    let name = format!("{NAME}::a_subthread_beside_its_parent_has_its_own_message_box");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, sub) = row.with_a_subthread(cx).await;
        row.resizes(1400., cx).await;
        let beside = Key::Subthread(sub);
        row.does(cx, |shell, window, cx| {
            let drag = shell.make_dragged_subthread(
                sub,
                "Its title".to_owned(),
                None,
                DragFrom::Overview,
                window,
                cx,
            );
            let drag = drag.expect("a subthread can be dragged");
            assert!(shell.is_drop_target_valid(&drag, DropTarget::Side, window, cx));
            shell.apply_tab_drop(&drag, DropTarget::Main, window, cx);
            assert_eq!(shell.at, At::Thread(sub), "from Overview to the left");
            shell.go_to_conversation(root, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            let from = DragFrom::TopTab;
            let drag =
                shell.make_dragged_subthread(sub, "Its title".to_owned(), None, from, window, cx);
            let drag = drag.expect("a subthread can be dragged");
            shell.apply_tab_drop(&drag, DropTarget::Side, window, cx);
            assert_eq!(shell.at, At::Thread(root));
            assert_eq!(shell.shown_split_key(window), Some(&beside));
            assert!(!shell.side.tabs.has_subthread(sub), "only in one place");
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(shell.beside.thread, Some(sub));
            assert_eq!(shell.composing(), Pane::Split, "what was just dropped");
            assert_eq!(shell.threads_on_screen(cx), [root, sub]);
            for (pane, thread, other) in [(Pane::Main, root, sub), (Pane::Split, sub, root)] {
                let count = |shell: &Shell, thread, cx: &App| {
                    let hub = shell.hub.read(cx);
                    hub.board.outbox().on_their_way(thread).len()
                };
                let before = (count(shell, thread, cx), count(shell, other, cx));
                let words = "Only for this one".to_owned();
                let field = shell.composer_in(pane).field_for_test();
                field.update(cx, |field, cx| field.set_value(words, window, cx));
                shell.composer_changed(pane, cx);
                shell.send(pane, window, cx);
                let after = (count(shell, thread, cx), count(shell, other, cx));
                assert_eq!(after, (before.0 + 1, before.1), "{pane:?}");
            }
        });
        let all = checks_every_width(&row, "thread beside a subthread", cx).await;
        assert!(all.is_empty(), "{}", all.join("\n"));
        row.resizes(1400., cx).await;
        row.does(cx, |shell, window, cx| {
            shell.restore_split(window, cx);
            let tab = shell.side.tabs.split_active().unwrap().clone();
            let drag = shell.make_dragged_tab(tab, DragFrom::SplitTab, None, None, window, cx);
            let drag = drag.expect("a tab can be dragged");
            assert!(shell.is_drop_target_valid(&drag, DropTarget::Main, window, cx));
            shell.apply_tab_drop(&drag, DropTarget::Main, window, cx);
            assert_eq!(shell.at, At::Thread(sub));
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(shell.beside.thread, None);
            assert!(shell.beside.page.is_none(), "its page is let go");
            shell.open_subthread_beside(sub, None, window, cx);
            assert_eq!(shell.at, At::Thread(root), "the parent takes its place");
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(shell.beside.thread, Some(sub));
            shell.go(At::New(None), window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(shell.beside.thread, None);
            assert_eq!(shell.composing(), Pane::Main);
            shell.go_to_conversation(root, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert_eq!(shell.beside.thread, Some(sub), "kept with its parent");
            shell.put_away(ArchiveThread { thread: sub }, window, cx);
            assert_eq!(shell.at, At::Thread(root));
            assert!(!shell.side.tabs.has_tab(&beside));
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, _, _| assert_eq!(shell.beside.thread, None));
    });
}

#[test]
fn typing_goes_to_the_conversation_last_chosen() {
    let name = format!("{NAME}::typing_goes_to_the_conversation_last_chosen");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, sub) = row.with_a_subthread(cx).await;
        row.resizes(1400., cx).await;
        let beside = Key::Subthread(sub);
        let types_in = |shell: &Shell, pane: Pane, window: &Window, cx: &App| {
            assert_eq!(shell.composing(), pane);
            assert!(shell.composer_in(pane).is_focused(window, cx), "{pane:?}");
        };
        row.does(cx, |shell, window, cx| {
            shell.open_subthread_beside(sub, None, window, cx);
            types_in(shell, Pane::Split, window, cx);
            shell.open_tool("files", Value::Null, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            types_in(shell, Pane::Main, window, cx);
            assert!(shell.beside.page.is_some(), "its tab is still there");
            shell.select_tab(&beside, window, cx);
            types_in(shell, Pane::Split, window, cx);
            shell.select_thread_tab(root, window, cx);
            types_in(shell, Pane::Main, window, cx);
            shell.select_tab(&beside, window, cx);
            types_in(shell, Pane::Split, window, cx);
            shell.expand_split(window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            shell.select_thread_tab(root, window, cx);
            types_in(shell, Pane::Main, window, cx);

            shell.go(At::Thread(sub), window, cx);
            assert_eq!(shell.at, At::Thread(root), "it's on the right already");
            types_in(shell, Pane::Split, window, cx);
            shell.append_to_composer(Pane::Split, "Overview", window, cx);
            assert!(
                shell
                    .composer_in(Pane::Split)
                    .value(cx)
                    .contains("Overview")
            );
            assert!(shell.composer_in(Pane::Main).value(cx).is_empty());

            assert!(shell.close_active_tab(window, cx));
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            types_in(shell, Pane::Main, window, cx);
            assert!(!shell.side.tabs.has_tab(&beside));
            shell.open_subthread_beside(sub, None, window, cx);
            shell.select_tab(&Key::Tool("files".to_owned()), window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            shell.close_tab(&beside, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, _, _| {
            assert!(shell.beside.page.is_none(), "closed behind another tab");
        });
    });
}

#[test]
fn stepping_and_expanding_take_typing_along() {
    let name = format!("{NAME}::stepping_and_expanding_take_typing_along");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, sub) = row.with_a_subthread(cx).await;
        row.resizes(1400., cx).await;
        let beside = Key::Subthread(sub);
        let types_in = |shell: &Shell, pane: Pane, window: &Window, cx: &App| {
            assert_eq!(shell.composing(), pane);
            assert!(shell.composer_in(pane).is_focused(window, cx), "{pane:?}");
        };
        row.does(cx, |shell, window, cx| {
            shell.open_subthread_beside(sub, None, window, cx);
            shell.open_tool("files", Value::Null, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            let (_, threads) = shell.thread_row(cx).unwrap();
            assert_eq!(threads, [root], "only the right pane has more tabs");
            types_in(shell, Pane::Main, window, cx);
            while shell.shown_split_key(window) != Some(&beside) {
                shell.step_tab(true, window, cx);
            }
            types_in(shell, Pane::Split, window, cx);
            window.blur(cx);
            shell.expand_split(window, cx);
            types_in(shell, Pane::Split, window, cx);
            window.blur(cx);
            shell.restore_split(window, cx);
            types_in(shell, Pane::Split, window, cx);
        });
    });
}

#[test]
fn a_subthread_is_in_one_place() {
    let name = format!("{NAME}::a_subthread_is_in_one_place");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, sub) = row.with_a_subthread(cx).await;
        row.resizes(1400., cx).await;
        let sibling = row.does(cx, |shell, _, cx| {
            shell.hub.update(cx, |hub, _| {
                let index = &hub.index;
                let mut others = index.threads.keys().copied();
                let other = others.find(|its| root_of(index, *its) != root).unwrap();
                hub.board.index.beneath(|index| {
                    let listed = index.threads.get_mut(&other).unwrap();
                    listed.summary.parent = Some(root);
                });
                other
            })
        });
        let beside = Key::Subthread(sub);
        row.does(cx, |shell, window, cx| {
            shell.go(At::Thread(sibling), window, cx);
        });
        draws(2, window, cx).await;
        let puts_it_beside = |shell: &mut Shell, owner, cx: &mut Context<Shell>| {
            let opens = |tabs: &mut Tabs| {
                tabs.close_subthread(sub);
                tabs.open_beside(sub, "Its title", 0);
            };
            shell.update_thread_tabs(owner, opens, cx);
        };
        row.does(cx, |shell, window, cx| {
            puts_it_beside(shell, sibling, cx);
            shell.go_to_conversation(root, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            shell.go(At::Thread(sub), window, cx);
            assert_eq!(shell.at, At::Thread(sub));
            shell.go_to_conversation(sibling, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert!(!shell.side.tabs.has_tab(&beside), "moved to the left");
            shell.go_to_conversation(root, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            shell.open_subthread_beside(sub, None, window, cx);
            assert!(shell.side.tabs.has_split_key(&beside));
            shell.go(At::New(None), window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            shell.go(At::Thread(sub), window, cx);
            assert_eq!(shell.at, At::Thread(sub), "on its own, as in a new window");
            let kept = shell.restored_tabs_of(root, cx).unwrap();
            assert!(kept.has_split_key(&beside), "another window keeps it");
            shell.hub_changed(window, cx);
            assert_eq!(shell.at, At::Thread(sub), "stays after the gateway's news");
        });
        draws(2, window, cx).await;
        let title = row.does(cx, |shell, _, cx| {
            let index = &shell.hub.read(cx).index;
            index.threads[&sub].summary.title.clone()
        });
        let close = format!("Close {title}");
        let shown = row.controls(cx);
        assert!(shown.iter().any(|(name, _)| *name == close), "{shown:?}");
    });
}

#[test]
fn closing_a_tab_ends_its_page_and_hiding_it_does_not() {
    let name = format!("{NAME}::closing_a_tab_ends_its_page_and_hiding_it_does_not");
    runs_in_a_window(&name, Scenario::default(), async |shell, window, cx| {
        let row = Row { shell, window };
        let (root, subthread) = row.with_a_subthread(cx).await;
        row.resizes(1900., cx).await;
        let page = Tab::page("http://localhost:3999/");
        let id = CardId::new(root, page.key.clone());
        row.does(cx, |shell, window, cx| {
            shell.go_to_conversation(root, window, cx);
            shell.open_split_tab(page.clone(), SplitOpen::Pinned, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert!(shell.cards.is_shown(&id));
            shell.go_to_conversation(subthread, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert!(shell.cards.contains(&id) && !shell.cards.is_shown(&id));
            assert!(
                !Shell::is_in_use_in_another_window(&id, cx),
                "it's in this one"
            );
            shell.go_to_conversation(root, window, cx);
        });
        let is_in_use = cx.update(|cx| Shell::is_in_use_in_another_window(&id, cx));
        assert!(is_in_use, "other windows know about it");
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert!(shell.cards.is_shown(&id));
            shell.close_tab(&page.key, window, cx);
            assert!(!shell.cards.contains(&id), "nothing of it goes on");
            shell.open_split_tab(page.clone(), SplitOpen::Pinned, window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            assert!(shell.cards.contains(&id));
            shell.hub.update(cx, |hub, cx| {
                hub.remember(cx, |prefs| drop(prefs.tabs.remove(&root)));
            });
            shell.sync_tabs_from_prefs(window, cx);
            assert!(!shell.cards.contains(&id), "closed in another window");
        });
    });
}
