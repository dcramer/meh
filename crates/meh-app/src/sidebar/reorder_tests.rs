use super::row_id;
use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::Then,
    shell::Shell,
    tab_drag::DropTarget,
};
use gpui_kit::*;
use meh_client::sidebar::{Group, SidebarDrop};
use meh_client::thread_menu::Action;
use meh_client_mock::Scenario;
use meh_link::api::{Index, News, SidebarSection};
use meh_proto::{
    event::Archived,
    id::{DeviceId, ThreadId},
};
use std::prelude::v1::test;

#[derive(Clone, Copy, Debug)]
enum Spot {
    Top(ThreadId),
    Middle(ThreadId),
    Bottom(ThreadId),
    Heading(Group),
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

    fn gets_at_once(&mut self, input: PlatformInput) {
        self.window
            .update(self.cx, |_, window, cx| window.dispatch_event(input, cx))
            .unwrap();
    }

    async fn gets(&mut self, input: PlatformInput) {
        self.gets_at_once(input);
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
            let sections = shell.sidebar.read(cx).sections(cx);
            let section = sections.into_iter().find(|its| its.group == group);
            let rows = section.map(|section| section.rows).unwrap_or_default();
            rows.into_iter().map(|row| row.thread).collect()
        })
    }

    async fn folds(&mut self, group: Group) {
        self.does(|shell, _, cx| {
            let sidebar = shell.sidebar.clone();
            sidebar.update(cx, |sidebar, cx| sidebar.toggle_section(group, cx));
        });
        draws(2, self.window, self.cx).await;
    }

    fn at(&mut self, spot: Spot) -> Point<Pixels> {
        self.does(|shell, _, cx| {
            let in_row = |thread, down| {
                let row = shell.spots.of(row_id(thread));
                point(row.center().x, row.top() + row.size.height * down)
            };
            let position = match spot {
                Spot::Top(thread) => in_row(thread, 0.1),
                Spot::Middle(thread) => in_row(thread, 0.5),
                Spot::Bottom(thread) => in_row(thread, 0.9),
                Spot::Heading(group) => {
                    let rects = shell.sidebar.read(cx).rects.borrow();
                    let section = rects.iter().find(|its| its.group == group);
                    let bounds = section.expect("it's shown during a drag").bounds;
                    point(bounds.center().x, bounds.top() + px(10.))
                }
            };
            let list = shell.spots.of("threads");
            assert!(
                list.contains(&position),
                "{spot:?} at {position:?} in {list:?}"
            );
            position
        })
    }

    async fn moves_to(&mut self, position: Point<Pixels>) {
        self.gets(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }))
        .await;
    }

    async fn picks_up_at(&mut self, position: Point<Pixels>) {
        self.gets(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..MouseDownEvent::default()
        }))
        .await;
        self.moves_to(position + point(px(8.), px(0.))).await;
    }

    async fn picks_up(&mut self, thread: ThreadId) {
        let position = self.at(Spot::Middle(thread));
        self.picks_up_at(position).await;
    }

    async fn drags(&mut self, thread: ThreadId, over: Spot) {
        self.picks_up(thread).await;
        let to = self.at(over);
        self.moves_to(to).await;
    }

    async fn lets_go(&mut self) {
        let position = self.does(|_, window, _| window.mouse_position());
        self.gets(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }))
        .await;
    }

    async fn drops(&mut self, thread: ThreadId, over: Spot) {
        self.drags(thread, over).await;
        self.lets_go().await;
    }

    fn is_dragging(&mut self) -> bool {
        self.does(|_, _, cx| cx.has_active_drag())
    }

    fn lands(&mut self) -> Option<SidebarDrop> {
        self.does(|shell, _, cx| {
            let DropTarget::SidebarRow(drop) = shell.tab_drag_target(cx)? else {
                return None;
            };
            let groups = [Group::Spaces, Group::Pinned, Group::Recent, Group::Other];
            groups.into_iter().find_map(|its| drop.over(its))
        })
    }

    fn shows_slot_to_pin(&mut self) -> bool {
        self.does(|shell, _, cx| {
            let rects = shell.sidebar.read(cx).rects.borrow();
            rects.iter().any(|its| its.group == Group::Pinned)
        })
    }

    async fn gateway_says(&mut self, change: impl FnOnce(&mut Index, DeviceId)) {
        self.does(|shell, _, cx| {
            shell.hub.update(cx, |hub, cx| {
                let own = hub.board.this_app().unwrap();
                let mut index = hub.board.index.beneath(|index| index.clone());
                change(&mut index, own);
                let index = Box::new(index);
                hub.board.hears(News::All { index });
                cx.notify();
            })
        });
        draws(2, self.window, self.cx).await;
    }

    async fn scrolls_by(&mut self, down: Pixels) {
        self.does(|shell, _, cx| {
            shell.sidebar.update(cx, |sidebar, cx| {
                let offset = sidebar.scroll.offset();
                sidebar.scroll.set_offset(offset - point(px(0.), down));
                cx.notify();
            });
        });
        draws(3, self.window, self.cx).await;
    }

    async fn undoes(&mut self) {
        let undo = self.does(|shell, _, _| shell.undo_for_test());
        self.clicks(&undo).await;
    }

    async fn clicks(&mut self, offer: &Then) {
        self.does(|shell, window, cx| offer(shell, window, cx));
        draws(2, self.window, self.cx).await;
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

const DRAGS: &str = "sidebar::reorder_tests::a_row_is_dragged_to_its_place";

#[test]
fn a_row_is_dragged_to_its_place() {
    runs(DRAGS, async |its| {
        its.folds(Group::Spaces).await;
        let recent = its.rows(Group::Recent);
        let [first, middle, last, other] = recent[..4] else {
            panic!("it has more threads");
        };
        its.drags(first, Spot::Heading(Group::Recent)).await;
        assert_eq!(its.lands(), None, "it's there already");
        assert!(its.shows_slot_to_pin());
        its.lets_go().await;
        assert_eq!(its.rows(Group::Pinned), []);
        its.drops(first, Spot::Heading(Group::Pinned)).await;
        assert_eq!(its.rows(Group::Pinned), [first]);

        its.pins(&[last, middle]).await;
        its.drops(first, Spot::Bottom(last)).await;
        assert_eq!(its.rows(Group::Pinned), [middle, last, first]);
        its.drops(first, Spot::Top(middle)).await;
        let pinned = [first, middle, last];
        assert_eq!(its.rows(Group::Pinned), pinned);
        its.is_settled().await;
        assert_eq!(its.rows(Group::Pinned), pinned, "the gateway agrees");

        its.drags(middle, Spot::Top(first)).await;
        its.presses("escape").await;
        its.lets_go().await;
        assert_eq!(its.rows(Group::Pinned), pinned, "it was canceled");
        for its_own in [Spot::Bottom(first), Spot::Top(middle), Spot::Bottom(middle)] {
            its.drags(middle, its_own).await;
            assert_eq!(its.lands(), None, "it's there already");
            its.lets_go().await;
        }

        its.drops(other, Spot::Top(last)).await;
        let on_top = [other, first, middle, last];
        assert_eq!(its.rows(Group::Pinned), on_top, "a new pin goes first");
        its.is_settled().await;
        its.drops(other, Spot::Heading(Group::Recent)).await;
        assert_eq!(its.rows(Group::Pinned), pinned);
        assert!(its.rows(Group::Recent).contains(&other));
        its.is_settled().await;

        its.folds(Group::Pinned).await;
        its.drops(other, Spot::Heading(Group::Pinned)).await;
        its.folds(Group::Pinned).await;
        assert_eq!(its.rows(Group::Pinned), on_top);
    });
}

const GONE: &str = "sidebar::reorder_tests::a_menu_does_nothing_once_its_thread_is_gone";

#[test]
fn a_menu_does_nothing_once_its_thread_is_gone() {
    runs(GONE, async |its| {
        let written = its.does(|shell, window, cx| {
            let gone = ThreadId::made_at(9_999);
            let before = shell.composer.value(cx).to_string();
            shell.run_thread_action(gone, Action::SetGoal, window, cx);
            (before, shell.composer.value(cx).to_string())
        });
        assert_eq!(written.0, written.1, "what's written for another thread");
    });
}

const SPACES: &str = "sidebar::reorder_tests::a_space_only_moves_among_spaces";

#[test]
fn a_space_only_moves_among_spaces() {
    runs(SPACES, async |its| {
        let pinned = its.rows(Group::Recent)[0];
        let spaces = its.rows(Group::Spaces);
        let (first, second) = (spaces[0], spaces[1]);
        its.picks_up(second).await;
        assert!(its.is_dragging());
        assert!(!its.shows_slot_to_pin());
        its.lets_go().await;

        its.pins(&[pinned]).await;
        for elsewhere in [Group::Pinned, Group::Recent] {
            its.drops(second, Spot::Heading(elsewhere)).await;
            assert_eq!(its.rows(Group::Spaces), spaces);
            assert_eq!(its.rows(Group::Pinned), [pinned]);
        }
        its.drops(second, Spot::Top(first)).await;
        its.is_settled().await;
        assert_eq!(its.rows(Group::Spaces)[..2], [second, first]);
    });
}

const UNPINNED: &str = "sidebar::reorder_tests::a_drag_ends_once_what_it_started_with_is_gone";

#[test]
fn a_drag_ends_once_what_it_started_with_is_gone() {
    runs(UNPINNED, async |its| {
        its.folds(Group::Spaces).await;
        let recent = its.rows(Group::Recent);
        let [first, middle, last, other] = recent[..4] else {
            panic!("it has more threads");
        };
        let sets_pinned = |thread, pinned| {
            move |index: &mut Index, _| {
                index.threads.get_mut(&thread).unwrap().summary.pinned = pinned;
            }
        };
        its.pins(&[last, middle, first]).await;
        its.drags(last, Spot::Top(first)).await;
        assert!(its.is_dragging());
        its.gateway_says(sets_pinned(last, false)).await;
        assert!(!its.is_dragging());
        its.lets_go().await;
        assert_eq!(
            its.rows(Group::Pinned),
            [first, middle],
            "it stays unpinned"
        );

        its.drags(other, Spot::Heading(Group::Pinned)).await;
        assert!(its.is_dragging());
        its.gateway_says(sets_pinned(other, true)).await;
        assert!(!its.is_dragging(), "it's pinned already");
        its.lets_go().await;

        its.gateway_says(sets_pinned(other, false)).await;
        its.drags(other, Spot::Heading(Group::Pinned)).await;
        assert!(its.is_dragging());
        its.gateway_says(|index, _| {
            let summary = &mut index.threads.get_mut(&other).unwrap().summary;
            summary.archived = Some(Archived::ByHand);
        })
        .await;
        assert!(!its.is_dragging(), "it's archived");
        its.lets_go().await;
        let is_pinned = |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            shell.hub.read(cx).index.threads[&other].summary.pinned
        };
        assert!(!its.does(is_pinned));

        its.drags(first, Spot::Heading(Group::Recent)).await;
        assert!(its.is_dragging());
        its.gateway_says(|index, _| {
            index.threads.remove(&first);
        })
        .await;
        assert!(!its.is_dragging(), "it's deleted");
        its.lets_go().await;
        assert_eq!(its.rows(Group::Pinned), [middle]);
    });
}

const QUICK: &str = "sidebar::reorder_tests::a_drop_before_the_next_frame_counts";

#[test]
fn a_drop_before_the_next_frame_counts() {
    runs(QUICK, async |its| {
        its.folds(Group::Spaces).await;
        let recent = its.rows(Group::Recent);
        let [first, last, other] = recent[..3] else {
            panic!("it has more threads");
        };
        its.pins(&[last, first]).await;
        let mut flicks = |from: Spot, to: Spot| {
            let (from, to) = (its.at(from), its.at(to));
            its.gets_at_once(PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                click_count: 1,
                ..MouseDownEvent::default()
            }));
            for position in [from + point(px(8.), px(0.)), to] {
                its.gets_at_once(PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::default(),
                }));
            }
            its.gets_at_once(PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: to,
                click_count: 1,
                ..MouseUpEvent::default()
            }));
        };
        flicks(Spot::Middle(last), Spot::Top(first));
        flicks(Spot::Middle(other), Spot::Heading(Group::Pinned));
        assert_eq!(its.rows(Group::Pinned), [other, last, first]);
    });
}

const FOLLOWS: &str =
    "sidebar::reorder_tests::a_dragged_row_lands_where_the_line_is_after_scrolling";

#[test]
fn a_dragged_row_lands_where_the_line_is_after_scrolling() {
    runs(FOLLOWS, async |its| {
        its.folds(Group::Spaces).await;
        let recent = its.rows(Group::Recent);
        its.pins(&recent).await;
        its.does(|_, window, _| window.resize(size(px(1100.), px(380.))));
        draws(3, its.window, its.cx).await;
        let pinned = its.rows(Group::Pinned);
        its.drags(pinned[0], Spot::Top(pinned[3])).await;
        let before = its.lands();
        assert!(before.is_some());
        let row = its.does(|shell, _, _| shell.spots.of(row_id(pinned[3])).size.height);
        its.scrolls_by(row + px(1.)).await;
        let after = its.lands();
        assert!(after.is_some());
        assert_ne!(after, before, "without the pointer moving");
        its.lets_go().await;
        let mut expected = pinned.clone();
        expected[..4].rotate_left(1);
        assert_eq!(its.rows(Group::Pinned), expected);
    });
}

const ARTIFACT: &str =
    "sidebar::reorder_tests::an_artifact_is_dropped_on_a_thread_in_a_scrolled_list";

#[test]
fn an_artifact_is_dropped_on_a_thread_in_a_scrolled_list() {
    runs(ARTIFACT, async |its| {
        let (artifact, owner) = its.does(|shell, _, cx| {
            let index = &shell.hub.read(cx).index;
            let artifact = index
                .artifacts
                .values()
                .find(|it| it.archived_at_ms.is_none());
            let artifact = artifact.expect("the mock has an artifact").id;
            let owner = meh_client::sidebar::owner_of_artifact(index, artifact).unwrap();
            shell
                .sidebar
                .update(cx, |sidebar, cx| sidebar.expand_artifacts(owner, cx));
            (artifact, owner)
        });
        its.does(|_, window, _| window.resize(size(px(1100.), px(420.))));
        draws(3, its.window, its.cx).await;
        let bounds = |its: &mut Its| {
            its.does(|shell, _, _| {
                let spot = SharedString::from(format!("space-art-row-{artifact}"));
                (shell.spots.of(spot), shell.spots.of("threads"))
            })
        };
        let (row, list) = bounds(its);
        its.scrolls_by(row.center().y - list.center().y).await;
        let (row, list) = bounds(its);
        assert!(list.contains(&row.center()), "{row:?} in {list:?}");
        its.picks_up_at(row.center()).await;
        its.scrolls_by(px(20.)).await;
        let (target, to) = its.does(|shell, _, cx| {
            let rows = shell.sidebar.read(cx).thread_rects();
            assert!(rows.iter().all(|(thread, _)| *thread != owner));
            let shown = rows.iter().rfind(|(_, row)| row.size.height > px(20.));
            let (thread, row) = shown.expect("a thread takes the artifact");
            (*thread, row.center())
        });
        its.moves_to(to).await;
        let is_over = |its: &mut Its| its.does(|shell, _, cx| shell.tab_drag_target(cx));
        assert_eq!(is_over(its), Some(DropTarget::SidebarThread(target)));
        its.scrolls_by(px(-31.)).await;
        let target = its.does(|shell, _, cx| {
            let rows = shell.sidebar.read(cx).thread_rects();
            rows.iter().find(|(_, row)| row.contains(&to)).unwrap().0
        });
        assert_eq!(is_over(its), Some(DropTarget::SidebarThread(target)));
        its.lets_go().await;
        let shell = its.shell.clone();
        until(its.cx, "the move", |cx| {
            let index = &shell.read(cx).hub.read(cx).index;
            (index.artifacts.get(&artifact)?.owner == target).then_some(())
        })
        .await;
    });
}

const ADOPTS: &str = "sidebar::reorder_tests::a_thread_dropped_on_a_space_goes_there_unless_undone";

#[test]
fn a_thread_dropped_on_a_space_goes_there_unless_undone() {
    runs(ADOPTS, async |its| {
        let [space, other] = its.rows(Group::Spaces)[..2] else {
            panic!("it has more spaces");
        };
        let recent = its.rows(Group::Recent);
        let (thread, second) = (recent[0], recent[1]);
        let parents = |its: &mut Its| {
            its.does(|shell, _, cx| {
                shell.hub.update(cx, |hub, _| {
                    let parent = |index: &Index| index.threads[&thread].summary.parent;
                    (
                        parent(&hub.board.index),
                        hub.board.index.beneath(|it| parent(it)),
                    )
                })
            })
        };
        let spaces_at = its.at(Spot::Middle(space));
        its.drags(thread, Spot::Middle(space)).await;
        let over = its.does(|shell, _, cx| shell.tab_drag_target(cx));
        assert_eq!(over, Some(DropTarget::SidebarThread(space)));
        assert!(its.shows_slot_to_pin());
        assert_eq!(its.at(Spot::Middle(space)), spaces_at, "nothing moved down");
        its.lets_go().await;
        assert_eq!(parents(its), (Some(space), None), "the gateway hears later");
        assert!(!its.rows(Group::Recent).contains(&thread));
        its.undoes().await;
        assert_eq!(parents(its), (None, None));
        assert_eq!(its.rows(Group::Recent), recent);

        its.drops(thread, Spot::Middle(space)).await;
        assert_eq!(parents(its), (Some(space), None));
        let older = its.does(|shell, _, _| shell.undo_for_test());
        its.drops(second, Spot::Middle(other)).await;
        its.clicks(&older).await;
        let shell = its.shell.clone();
        until(its.cx, "the first move", |cx| {
            shell.update(cx, |shell, cx| {
                shell.hub.update(cx, |hub, _| {
                    let index = &mut hub.board.index;
                    let parent = index.beneath(|it| it.threads[&thread].summary.parent);
                    (parent == Some(space)).then_some(())
                })
            })
        })
        .await;
        its.undoes().await;
        assert!(its.rows(Group::Recent).contains(&second));
        assert_eq!(
            parents(its),
            (Some(space), Some(space)),
            "only the last is undone"
        );
    });
}

const KEYS: &str = "sidebar::reorder_tests::a_row_moves_by_its_keys";

#[test]
fn a_row_moves_by_its_keys() {
    runs(KEYS, async |its| {
        its.folds(Group::Spaces).await;
        let recent = its.rows(Group::Recent);
        let [first, middle, last] = recent[..3] else {
            panic!("it has more threads");
        };
        its.pins(&[last, middle, first]).await;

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
        let most = its.does(|shell, _, cx| shell.sidebar.read(cx).scroll.max_offset().y);
        assert!(most > px(0.), "they don't all fit");
    });
}

const OLDER: &str = "sidebar::reorder_tests::an_older_gateway_only_pins_and_unpins";

#[test]
fn an_older_gateway_only_pins_and_unpins() {
    runs(OLDER, async |its| {
        let recent = its.rows(Group::Recent);
        let [first, last, other] = recent[..3] else {
            panic!("it has more threads");
        };
        let spaces = its.rows(Group::Spaces);
        its.pins(&[last, first]).await;
        its.gateway_says(|index, _| index.sidebar_order = None)
            .await;
        its.drags(spaces[1], Spot::Top(spaces[0])).await;
        assert!(!its.is_dragging());
        its.lets_go().await;

        its.folds(Group::Spaces).await;
        its.drops(last, Spot::Top(first)).await;
        assert_eq!(its.rows(Group::Pinned), [first, last]);
        its.drops(other, Spot::Top(last)).await;
        assert!(its.rows(Group::Pinned).contains(&other));
        its.drops(first, Spot::Heading(Group::Recent)).await;
        assert!(!its.rows(Group::Pinned).contains(&first));
    });
}

const READS: &str = "sidebar::reorder_tests::an_app_that_may_only_read_drags_nothing";

#[test]
fn an_app_that_may_only_read_drags_nothing() {
    runs(READS, async |its| {
        let recent = its.rows(Group::Recent);
        let [first, last, other] = recent[..3] else {
            panic!("it has more threads");
        };
        let spaces = its.rows(Group::Spaces);
        its.pins(&[last, first]).await;
        its.gateway_says(|index, own| {
            let app = index.state.devices.get_mut(&own).unwrap();
            app.may = Some(["read".to_owned()].into());
        })
        .await;
        for (thread, over) in [(spaces[1], spaces[0]), (last, first), (other, first)] {
            let to = its.at(Spot::Top(over));
            its.picks_up(thread).await;
            its.moves_to(to).await;
            assert!(!its.is_dragging());
            its.lets_go().await;
        }
        assert_eq!(its.rows(Group::Pinned), [first, last]);
        assert_eq!(its.rows(Group::Spaces), spaces);
    });
}
