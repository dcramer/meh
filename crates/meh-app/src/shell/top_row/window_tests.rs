use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    shell::{At, Shell},
    tab_drag::DropTarget,
    titlebar,
    ui_inspector::CONTROLS,
};
use gpui_kit::*;
use meh_client::tabs::{Key, root_of};
use meh_client_mock::Scenario;
use meh_proto::id::ThreadId;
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
                let tabs = shell.side.tabs.split.iter();
                let tabs: Vec<_> = tabs.map(|tab| shell.tab_title(tab, cx)).collect();
                (
                    shell.is_narrow_workspace(window),
                    shell.is_side_alone(window),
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
            let place = match its {
                "space" => " settings",
                _ => "pull request",
            };
            let is_below = |its: &Control| its.1[0].bottom() <= px(titlebar::HEADER + 48.);
            let near = || everything.iter().filter(|its| is_below(its));
            if its != "subthread" && !is_alone && !near().any(|(name, _)| name.contains(place)) {
                lost.push("where it is");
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

            shell.select_split_tab(&files, window, cx);
            shell.expand_split(window, cx);
        });
        draws(2, window, cx).await;
        row.does(cx, |shell, window, cx| {
            let tab = shell.side.tabs.split_active().unwrap().clone();
            let drag = shell.make_dragged_tab(
                tab,
                crate::tab_drag::DragFrom::SplitTab,
                None,
                None,
                window,
                cx,
            );
            let drag = drag.expect("a tab can be dragged");
            assert!(shell.is_drop_target_valid(&drag, DropTarget::Side, window, cx));
            shell.apply_tab_drop(&drag, DropTarget::Side, window, cx);
            assert!(shell.is_right_pane_visible(window));
            assert_eq!(shell.side.tabs.split_active_key(), Some(&files));
            assert!(!shell.is_drop_target_valid(&drag, DropTarget::Side, window, cx));
        });
    });
}
