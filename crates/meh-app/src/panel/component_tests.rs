use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    shell::Shell,
    ui_inspector,
};
use gpui_kit::*;
use meh_client_mock::{Page, Scenario, pages};
use meh_link::api::views::{Looked, Saw};
use serde_json::{Value, json};
use std::prelude::v1::test;

const NAME: &str = "panel::component_tests";
const EVERY_PART: &str = "own:every-part";
const LEAST_ROOM: Pixels = px(90.);

#[test]
fn the_first_half_of_the_parts_is_drawn_usual_long_empty_and_failed() {
    let name = format!("{NAME}::the_first_half_of_the_parts_is_drawn_usual_long_empty_and_failed");
    let (first, _) = halves();
    runs_in_a_window(&name, Scenario::Parts, async |shell, window, cx| {
        opens_each(first, shell, window, cx).await;
    });
}

#[test]
fn the_other_half_of_the_parts_is_drawn_usual_long_empty_and_failed() {
    let name = format!("{NAME}::the_other_half_of_the_parts_is_drawn_usual_long_empty_and_failed");
    let (_, other) = halves();
    runs_in_a_window(&name, Scenario::Parts, async |shell, window, cx| {
        opens_each(other, shell, window, cx).await;
    });
}

#[test]
fn a_large_diff_draws_only_whats_seen() {
    let name = format!("{NAME}::a_large_diff_draws_only_whats_seen");
    runs_in_a_window(&name, Scenario::Parts, opens_a_large_diff);
}

fn halves() -> (&'static [Page], &'static [Page]) {
    pages().split_at(pages().len() / 2)
}

async fn opens_each(
    pages: &[Page],
    shell: Entity<Shell>,
    window: AnyWindowHandle,
    cx: &mut AsyncApp,
) {
    for page in pages {
        let looked = json!({"view": page.view, "as_of": "", "from": ""});
        let looked: Looked = serde_json::from_value(looked).unwrap();
        let Saw::View(its) = looked.is else {
            panic!("{} failed", page.name);
        };
        for at in [Value::Null, json!({"part": page.name})] {
            ui_inspector::ROOM.with_borrow_mut(Vec::clear);
            ui_inspector::LAST_DRAWN_VIEW.with_borrow_mut(|last| *last = None);
            let is_the_list = at.is_null();
            let opens = window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| shell.open_tool(EVERY_PART, at, window, cx));
            });
            opens.unwrap();
            let is_there = |_: &mut App| {
                ui_inspector::LAST_DRAWN_VIEW.with_borrow(|view| {
                    let is_its = view.as_ref() == Some(&*its);
                    (view.is_some() && is_its != is_the_list).then_some(())
                })
            };
            until(cx, &page.name, is_there).await;
            draws(if is_the_list { 2 } else { 1 }, window, cx).await;
        }
        for words in &page.has_room {
            let drawn = ui_inspector::ROOM.with_borrow(Clone::clone).into_iter();
            let its = drawn.filter(|(name, _)| name == words).map(|(_, at)| at);
            let its: Vec<_> = its.collect();
            let is_seen = |[whole, seen]: &[Bounds<Pixels>; 2]| {
                let is_inside = whole.left() >= seen.left() && whole.right() <= seen.right();
                is_inside && whole.size.width >= LEAST_ROOM
            };
            let has_room = !its.is_empty() && its.iter().all(is_seen);
            assert!(has_room, "“{words}” on {}: {its:?}", page.name);
        }
        let drawn = ui_inspector::ROOM.with_borrow(Clone::clone).into_iter();
        let beside = drawn.filter(|(name, _)| page.in_one_line.iter().any(|its| name == its));
        let beside: Vec<_> = beside.map(|(_, [whole, _])| whole.top()).collect();
        assert!(beside.len() >= page.in_one_line.len(), "{beside:?}");
        assert!(beside.windows(2).all(|two| two[0] == two[1]), "{beside:?}");
    }
}

async fn opens_a_large_diff(shell: Entity<Shell>, window: AnyWindowHandle, cx: &mut AsyncApp) {
    ui_inspector::LAST_DRAWN_VIEW.with_borrow_mut(|last| *last = None);
    crate::panel::code::RENDERED_DIFF_LINES.store(0, std::sync::atomic::Ordering::Relaxed);
    window
        .update(cx, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_tool(EVERY_PART, json!({"part": "large-diff"}), window, cx)
            });
        })
        .unwrap();
    until(cx, "large-diff", |_: &mut App| {
        ui_inspector::LAST_DRAWN_VIEW.with_borrow(|view| {
            matches!(
                view.as_ref(),
                Some(meh_proto::ui::View::Diff { path, .. }) if path == "src/large.rs"
            )
            .then_some(())
        })
    })
    .await;
    draws(1, window, cx).await;
    let rendered =
        crate::panel::code::RENDERED_DIFF_LINES.load(std::sync::atomic::Ordering::Relaxed);
    assert!(
        rendered > 0 && rendered < 400,
        "10,000-line diff must only render viewport + overscan rows, rendered {rendered}"
    );
}
