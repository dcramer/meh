use super::{NEW_MENU_BUTTON, SidebarEvent, row_id};
use crate::{
    NextThread, ShowKeys,
    linux::mock_shell::{draws, runs_in_a_window, until},
    motion::Pace,
    shell::{At, Shell},
    tab_drag::DropTarget,
};
use gpui_kit::*;
use meh_client::sidebar::{Group, Page};
use meh_client_mock::Scenario;
use meh_link::api::SidebarSection;
use meh_proto::id::ThreadId;
use std::prelude::v1::test;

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

    fn gets(&mut self, input: PlatformInput) {
        self.window
            .update(self.cx, |_, window, cx| window.dispatch_event(input, cx))
            .unwrap();
    }

    fn types(&mut self, key: &'static str) {
        let key = Keystroke::parse(key).unwrap();
        self.window
            .update(self.cx, |_, window, cx| window.dispatch_keystroke(key, cx))
            .unwrap();
    }

    fn points_at(&mut self, position: Point<Pixels>) {
        self.gets(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
    }

    fn renders(&mut self) -> usize {
        for _ in 0..3 {
            self.window
                .update(self.cx, |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
        self.does(|shell, _, cx| shell.sidebar.read(cx).renders)
    }

    fn redraws(&mut self, change: impl FnOnce(&mut Self)) -> bool {
        let before = self.renders();
        change(self);
        self.renders() > before
    }

    fn row(&mut self, thread: ThreadId) -> Bounds<Pixels> {
        self.does(|shell, _, _| shell.spots.of(row_id(thread)))
    }

    fn rows(&mut self) -> Vec<ThreadId> {
        self.does(|shell, _, cx| {
            let sections = shell.sidebar.read(cx).sections(cx).into_iter();
            sections
                .flat_map(|its| its.rows)
                .map(|row| row.thread)
                .collect()
        })
    }

    fn goes(&mut self, at: At) {
        self.does(|shell, window, cx| shell.go(at, window, cx));
        self.renders();
    }

    fn open(&mut self) -> At {
        self.does(|shell, _, _| shell.at)
    }
}

fn runs(name: &str, test: impl AsyncFnOnce(&mut Its) + 'static) {
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        cx.update(|cx| cx.set_reduce_motion(true));
        window
            .update(cx, |_, window, _| {
                window.resize(size(px(1200.), px(720.)));
            })
            .unwrap();
        draws(3, window, cx).await;
        test(&mut Its { shell, window, cx }).await;
    });
}

const REDRAWS: &str = "sidebar::redraw_tests::only_what_it_shows_redraws_the_sidebar";

#[test]
fn only_what_it_shows_redraws_the_sidebar() {
    runs(REDRAWS, async |its| {
        let rows = its.rows();
        let (first, last) = (rows[0], rows[rows.len() - 1]);
        let over_the_conversation = point(px(700.), px(300.));
        its.points_at(over_the_conversation);
        assert!(!its.redraws(|_| {}), "nothing happened");

        its.does(|shell, window, cx| shell.composer.focus(window, cx));
        its.types("h");
        let typed = its.redraws(|its| {
            for key in ["e", "y"] {
                its.types(key);
                its.renders();
            }
        });
        assert!(!typed, "typing, once the keyboard took over from the mouse");
        let message = its.does(|shell, _, cx| shell.composer.value(cx));
        assert!(message.contains("hey"), "it was typed: {message}");

        let says = |its: &mut Its| {
            its.does(|shell, _, cx| shell.hub.update(cx, |_, cx| cx.notify()));
        };
        assert!(!its.redraws(says), "news that changes no row");
        its.points_at(over_the_conversation);
        assert!(
            !its.redraws(|its| {
                for right in [0., 90., 180.] {
                    its.points_at(over_the_conversation + point(px(right), px(0.)));
                    its.renders();
                }
            }),
            "pointing elsewhere, once the mouse took over again"
        );

        its.window
            .update(its.cx, |_, window, cx| {
                window.dispatch_action(Box::new(ShowKeys), cx);
            })
            .unwrap();
        its.renders();
        assert!(its.does(|shell, _, _| shell.over.is_some()));
        assert!(
            !its.redraws(|its| {
                its.gets(PlatformInput::Scroll(ScrollEvent {
                    position: point(px(600.), px(360.)),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-60.))),
                    ..ScrollEvent::default()
                }));
            }),
            "scrolling a dialog"
        );
        its.does(|shell, window, cx| shell.dismiss(window, cx));

        let renames = |its: &mut Its| {
            its.does(|shell, _, cx| {
                shell.hub.update(cx, |hub, cx| {
                    hub.board.index.beneath(|index| {
                        let listed = index.threads.get_mut(&last).unwrap();
                        "Another name".clone_into(&mut listed.summary.title);
                    });
                    cx.notify();
                });
            });
        };
        assert!(its.redraws(renames), "a row's name");
        let row = its.row(first).center();
        assert!(its.redraws(|its| its.points_at(row)), "pointing at a row");
        let goes = |its: &mut Its| {
            its.does(|shell, window, cx| shell.go(At::Settings(Page::General), window, cx));
        };
        assert!(its.redraws(goes), "the settings");
        let resizes = |its: &mut Its| {
            its.does(|_, window, cx| {
                cx.refresh_windows();
                window.refresh();
            });
        };
        assert!(its.redraws(resizes), "a theme or a size");
    });
}

const UNNOTICED: &str = "sidebar::redraw_tests::what_changes_while_drawing_still_reaches_it";

#[test]
fn what_changes_while_drawing_still_reaches_it() {
    runs(UNNOTICED, async |its| {
        its.does(|shell, window, _| {
            shell.at = At::Activity;
            window.refresh();
        });
        its.renders();
        let at = its.does(|shell, _, cx| shell.sidebar.read(cx).inputs().at);
        assert_eq!(at, At::Activity, "nobody said it changed");
    });
}

const HIDDEN: &str = "sidebar::redraw_tests::keys_go_through_the_threads_of_a_hidden_sidebar";

#[test]
fn keys_go_through_the_threads_of_a_hidden_sidebar() {
    runs(HIDDEN, async |its| {
        its.does(|shell, window, cx| shell.turn_sidebar(window, cx));
        its.renders();
        assert!(its.does(|shell, window, _| shell.is_sidebar_hidden(window)));
        let rows = its.rows();
        its.does(|shell, window, cx| shell.go(At::Thread(rows[0]), window, cx));
        its.does(|shell, _, cx| {
            shell.hub.update(cx, |hub, cx| {
                hub.board.index.beneath(|index| {
                    index.threads.remove(&rows[1]);
                });
                cx.notify();
            });
        });
        let before = its.renders();
        its.window
            .update(its.cx, |_, window, cx| {
                window.dispatch_action(Box::new(NextThread), cx);
            })
            .unwrap();
        assert_eq!(its.renders(), before, "it isn't drawn");
        assert_eq!(its.open(), At::Thread(rows[2]), "past the one that's gone");
    });
}

const DROPS: &str = "sidebar::redraw_tests::a_hidden_sidebar_takes_no_drops";

#[test]
fn a_hidden_sidebar_takes_no_drops() {
    runs(DROPS, async |its| {
        let places = |its: &mut Its| {
            its.renders();
            its.does(|shell, _, cx| shell.sidebar.read(cx).rects.borrow().len())
        };
        let shown = places(its);
        assert!(shown > 0);
        its.does(|shell, window, cx| shell.turn_sidebar(window, cx));
        assert_eq!(places(its), 0, "hidden");
        its.does(|shell, window, cx| shell.turn_sidebar(window, cx));
        assert_eq!(places(its), shown, "it's back");
    });
}

const COVERS: &str = "sidebar::redraw_tests::its_menus_stay_above_web_pages";

#[test]
fn its_menus_stay_above_web_pages() {
    runs(COVERS, async |its| {
        let thread = its.rows()[0];
        let at = its.row(thread).center();
        its.does(|shell, _, cx| {
            shell.sidebar.update(cx, |_, cx| {
                cx.emit(SidebarEvent::ShowThreadMenu { thread, at });
            });
        });
        its.renders();
        its.points_at(point(px(1100.), px(700.)));
        let covered = |its: &mut Its| {
            its.does(|shell, _, _| {
                let holes = shell.holes.0.borrow();
                holes
                    .iter()
                    .any(|hole| hole.contains(&(at + point(px(20.), px(20.)))))
            })
        };
        assert!(covered(its), "it opened");
        assert!(!its.redraws(|its| its.does(|_, _, cx| cx.notify())));
        assert!(covered(its), "also when the sidebar isn't drawn again");
    });
}

const TOGGLES: &str = "sidebar::redraw_tests::a_second_click_closes_the_menu_a_button_opened";

#[test]
fn a_second_click_closes_the_menu_a_button_opened() {
    runs(TOGGLES, async |its| {
        for button in [NEW_MENU_BUTTON, "devices"] {
            for is_open in [true, false] {
                let at = its.does(|shell, _, _| shell.spots.of(button).center());
                its.gets(PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    click_count: 1,
                    ..MouseDownEvent::default()
                }));
                its.renders();
                its.gets(PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    click_count: 1,
                    ..MouseUpEvent::default()
                }));
                its.renders();
                let opened = its.does(|shell, _, _| shell.over.is_some());
                assert_eq!(opened, is_open, "{button}");
            }
        }
    });
}

const PASSES: &str = "sidebar::redraw_tests::a_row_on_its_way_takes_a_click_alone";

#[test]
fn a_row_on_its_way_takes_a_click_alone() {
    runs(PASSES, async |its| {
        let folds_spaces = |its: &mut Its| {
            its.does(|shell, _, cx| {
                shell.sidebar.update(cx, |sidebar, cx| {
                    sidebar.toggle_section(Group::Spaces, cx);
                });
            });
            its.renders();
        };
        let opens_only = |its: &mut Its, thread: ThreadId| {
            let at = its.row(thread).center();
            let mut others = its.rows();
            others.retain(|&other| other != thread);
            assert!(
                others.into_iter().any(|other| its.row(other).contains(&at)),
                "it's over another row"
            );
            let (button, click_count) = (MouseButton::Left, 1);
            its.gets(PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: at,
                click_count,
                ..MouseDownEvent::default()
            }));
            its.gets(PlatformInput::MouseUp(MouseUpEvent {
                button,
                position: at,
                click_count,
                ..MouseUpEvent::default()
            }));
            assert_eq!(its.open(), At::Thread(thread));
        };
        let spaces = its.does(|shell, _, cx| {
            let index = &shell.hub.read(cx).index;
            index.sidebar_items_in(SidebarSection::Spaces)
        });
        let first = its.rows()[0];
        let below = its.rows()[spaces.len()];
        folds_spaces(its);
        its.goes(At::Settings(Page::General));
        its.cx.update(|cx| {
            cx.set_reduce_motion(false);
            cx.set_global(Pace(1000.));
        });
        its.goes(At::New(None));
        folds_spaces(its);
        opens_only(its, below);

        its.goes(At::Settings(Page::General));
        its.goes(At::New(None));
        let last = its.rows()[spaces.len() - 1];
        let let_go = its.row(first).center();
        its.does(|shell, _, cx| {
            let places = &shell.sidebar.read(cx).places;
            places.dropped(last.to_string(), let_go);
            shell.hub.update(cx, |hub, cx| {
                hub.board.index.beneath(|index| {
                    let mut order = index.sidebar_order.clone().unwrap_or_default();
                    let mut spaces = spaces;
                    spaces.rotate_right(1);
                    order.0.insert(SidebarSection::Spaces, spaces);
                    index.sidebar_order = Some(order);
                });
                cx.notify();
            });
        });
        its.renders();
        assert_eq!(its.rows()[..2], [last, first]);
        opens_only(its, last);
    });
}

const DRAGS: &str = "sidebar::redraw_tests::rows_take_drops_after_it_was_reused";

#[test]
fn rows_take_drops_after_it_was_reused() {
    runs(DRAGS, async |its| {
        let thread = its.does(|shell, _, cx| {
            let sections = shell.sidebar.read(cx).sections(cx);
            let recent = sections.iter().find(|its| its.group == Group::Recent);
            recent.expect("it has recent threads").rows[0].thread
        });
        let space = its.rows()[0];
        for _ in 0..3 {
            assert!(!its.redraws(|its| its.does(|_, _, cx| cx.notify())));
        }
        let (from, to) = (its.row(thread).center(), its.row(space).center());
        its.gets(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            click_count: 1,
            ..MouseDownEvent::default()
        }));
        for position in [from + point(px(8.), px(0.)), to] {
            its.gets(PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }));
            its.renders();
        }
        let target = its.does(|shell, _, cx| shell.tab_drag_target(cx));
        assert_eq!(target, Some(DropTarget::SidebarThread(space)));
        let shell = its.shell.clone();
        its.gets(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            click_count: 1,
            ..MouseUpEvent::default()
        }));
        until(its.cx, "the move", |cx| {
            let index = &shell.read(cx).hub.read(cx).index;
            (index.threads[&thread].summary.parent == Some(space)).then_some(())
        })
        .await;
    });
}
