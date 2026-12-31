use super::row_id;
use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::Overlay,
    shell::Shell,
};
use gpui_kit::*;
use meh_client::sidebar::Group;
use meh_client_mock::Scenario;
use meh_link::api::{Index, SidebarSection};
use meh_proto::id::ThreadId;
use std::prelude::v1::test;

#[derive(Clone, Copy, Debug)]
enum Spot {
    Top(ThreadId),
    Middle(ThreadId),
    Bottom(ThreadId),
}

struct Its<'a> {
    shell: Entity<Shell>,
    window: AnyWindowHandle,
    cx: &'a mut AsyncApp,
}

impl Its<'_> {
    fn does<T>(
        &mut self,
        does: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> T,
    ) -> T {
        let shell = self.shell.clone();
        let done = self.window.update(self.cx, |_, window, cx| {
            shell.update(cx, |shell, cx| does(shell, window, cx))
        });
        done.unwrap()
    }

    async fn gets(&mut self, input: PlatformInput) {
        self.window
            .update(self.cx, |_, window, cx| window.dispatch_event(input, cx))
            .unwrap();
        draws(2, self.window, self.cx).await;
    }

    async fn presses(&mut self, key: &'static str) {
        self.gets(PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }))
        .await;
    }

    fn rows(&mut self, group: Group) -> Vec<ThreadId> {
        self.does(|shell, _, cx| {
            let sections = shell.listed(cx);
            let section = sections.into_iter().find(|its| its.group == group);
            let rows = section.map(|section| section.rows).unwrap_or_default();
            rows.into_iter().map(|row| row.thread).collect()
        })
    }

    async fn folds(&mut self, group: Group) {
        self.does(|shell, _, cx| shell.toggle_section(group, cx));
        draws(2, self.window, self.cx).await;
    }

    fn at(&mut self, spot: Spot) -> Point<Pixels> {
        self.does(|shell, _, _| {
            let (thread, down) = match spot {
                Spot::Top(thread) => (thread, 0.1),
                Spot::Middle(thread) => (thread, 0.5),
                Spot::Bottom(thread) => (thread, 0.9),
            };
            let row = shell.spots.of(row_id(thread));
            let position = point(row.center().x, row.top() + row.size.height * down);
            let list = shell.spots.of("threads");
            assert!(
                list.contains(&position),
                "{spot:?} at {position:?} in {list:?}"
            );
            position
        })
    }

    async fn focuses(&mut self, thread: ThreadId) {
        let position = self.at(Spot::Middle(thread));
        self.gets(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..MouseDownEvent::default()
        }))
        .await;
        self.gets(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: point(position.x, px(0.)),
            click_count: 1,
            ..MouseUpEvent::default()
        }))
        .await;
    }

    async fn pins(&mut self, threads: &[ThreadId]) {
        for &thread in threads {
            self.does(|shell, _, cx| shell.pin(thread, true, cx));
        }
        self.is_settled().await;
    }

    async fn is_settled(&mut self) {
        let shell = self.shell.clone();
        until(self.cx, "what the gateway has", |cx| {
            shell.update(cx, |shell, cx| {
                shell.hub.update(cx, |hub, _| {
                    let order = |index: &Index| {
                        let sections = [SidebarSection::Spaces, SidebarSection::Pinned];
                        sections.map(|section| index.sidebar_items_in(section))
                    };
                    let shown = order(&hub.board.index);
                    let is_there = hub.board.index.beneath(|index| order(index) == shown);
                    is_there.then_some(())
                })
            })
        })
        .await;
        draws(2, self.window, self.cx).await;
    }

    async fn menu(&mut self, thread: ThreadId) -> Vec<(String, bool)> {
        self.does(|shell, window, cx| {
            shell.show_thread_menu(thread, point(px(20.), px(20.)), window, cx)
        });
        draws(2, self.window, self.cx).await;
        let lines = self.does(|shell, _, cx| {
            let Some(Overlay::List(list)) = &shell.over else {
                panic!("its menu is open");
            };
            assert_eq!(list.scroll.max_offset().y, px(0.), "all of it is shown");
            let moves = |title: &str| title.starts_with("Move ");
            let lines = shell.lines(cx).into_iter();
            let lines = lines.filter(|line| moves(&line.title));
            lines.map(|line| (line.title, line.off)).collect()
        });
        self.does(|shell, window, cx| shell.dismiss(window, cx));
        draws(2, self.window, self.cx).await;
        lines
    }
}

fn runs(name: &str, test: impl AsyncFnOnce(&mut Its) + 'static) {
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        cx.update(|cx| cx.set_reduce_motion(true));
        let mut its = Its { shell, window, cx };
        for thread in its.rows(Group::Pinned) {
            its.does(|shell, _, cx| shell.pin(thread, false, cx));
        }
        its.is_settled().await;
        test(&mut its).await;
    });
}

const KEYS: &str = "sidebar::reorder_tests::a_row_moves_by_its_keys_and_its_menu";

#[test]
fn a_row_moves_by_its_keys_and_its_menu() {
    runs(KEYS, async |its| {
        its.folds(Group::Spaces).await;
        let recent = its.rows(Group::Recent);
        let [first, middle, last] = recent[..3] else {
            panic!("it has more threads");
        };
        its.pins(&[first]).await;
        assert_eq!(its.menu(first).await, [], "it has nowhere to go");
        its.does(|shell, _, cx| shell.pin(first, false, cx));
        its.is_settled().await;
        its.pins(&[last, middle, first]).await;
        let lines = |up, down| [("Move up".into(), up), ("Move down".into(), down)];
        assert_eq!(its.menu(first).await, lines(true, false));
        assert_eq!(its.menu(middle).await, lines(false, false));
        assert_eq!(its.menu(last).await, lines(false, true));
        for unpinned in its.rows(Group::Recent) {
            assert_eq!(its.menu(unpinned).await, []);
        }

        its.focuses(first).await;
        for order in [[middle, first, last], [middle, last, first]] {
            its.presses("alt-down").await;
            assert_eq!(its.rows(Group::Pinned), order, "and it keeps the keyboard");
        }
        its.presses("alt-down").await;
        assert_eq!(its.rows(Group::Pinned), [middle, last, first]);
        its.presses("alt-up").await;
        its.is_settled().await;
        assert_eq!(its.rows(Group::Pinned), [middle, first, last]);

        its.presses("shift-f10").await;
        its.presses("alt-up").await;
        assert_eq!(its.rows(Group::Pinned), [first, middle, last]);
        assert!(its.does(|shell, _, _| shell.over.is_none()));
        its.presses("alt-down").await;
        assert_eq!(its.rows(Group::Pinned), [middle, first, last]);
    });
}

const DISABLED: &str = "sidebar::reorder_tests::a_move_that_cant_be_made_leaves_the_menu_open";

#[test]
fn a_move_that_cant_be_made_leaves_the_menu_open() {
    runs(DISABLED, async |its| {
        its.folds(Group::Spaces).await;
        let recent = its.rows(Group::Recent);
        let [first, last] = recent[..2] else {
            panic!("it has more threads");
        };
        its.pins(&[last, first]).await;
        its.focuses(first).await;
        its.presses("shift-f10").await;
        for key in ["alt-up", "down", "enter"] {
            its.presses(key).await;
            assert!(its.does(|shell, _, _| shell.over.is_some()), "{key}");
            assert_eq!(its.rows(Group::Pinned), [first, last]);
        }
        its.presses("down").await;
        its.presses("enter").await;
        assert!(its.does(|shell, _, _| shell.over.is_none()));
        assert_eq!(its.rows(Group::Pinned), [last, first]);
    });
}

const SCROLLS: &str = "sidebar::reorder_tests::a_row_moved_by_its_keys_stays_in_view";

#[test]
fn a_row_moved_by_its_keys_stays_in_view() {
    runs(SCROLLS, async |its| {
        let recent = its.rows(Group::Recent);
        its.pins(&recent).await;
        let first = its.rows(Group::Pinned)[0];
        its.focuses(first).await;
        for (key, last) in [("alt-down", recent.len() - 1), ("alt-up", 0)] {
            for _ in 1..recent.len() {
                its.presses(key).await;
                its.at(Spot::Top(first));
                its.at(Spot::Bottom(first));
            }
            assert_eq!(its.rows(Group::Pinned)[last], first);
        }
        let most = its.does(|shell, _, _| shell.sidebar_scroll.max_offset().y);
        assert!(most > px(0.), "they don't all fit");
    });
}
