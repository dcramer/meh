use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    shell::{At, Shell},
    ui_inspector::{CONTROLS, ROOM},
};
use gpui_kit::*;
use meh_client::{client_state::Ended, query::LiveQueries};
use meh_client_mock::Scenario;
use meh_link::api::{
    Index,
    threads::Left,
    views::{Looked, Saw},
};
use meh_proto::{
    artifact::{ArtifactKind, ArtifactSummary},
    event::BackgroundTask,
    id::{ArtifactId, ThreadId},
    thread::ThreadTarget,
    ui::View,
};
use std::{prelude::v1::test, sync::Arc};

type Drawn = Vec<(String, Bounds<Pixels>)>;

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
        let done = self.window.update(cx, |_, window, cx| {
            shell.update(cx, |shell, cx| does(shell, window, cx))
        });
        done.unwrap()
    }

    fn changes(&self, cx: &mut AsyncApp, change: impl FnOnce(&mut Index)) {
        self.does(cx, |shell, _, cx| {
            shell.hub.update(cx, |hub, cx| {
                hub.board.index.beneath(change);
                cx.notify();
            });
        });
    }

    async fn opens(&self, thread: ThreadId, cx: &mut AsyncApp) {
        self.does(cx, |shell, window, cx| {
            shell.go(At::Thread(thread), window, cx);
            shell.show_overview(window, cx);
        });
        let shell = self.shell.clone();
        until(cx, "its panels", |cx| {
            shell.read(cx).side.panels().here().map(|_| ())
        })
        .await;
    }

    async fn draws(&self, cx: &mut AsyncApp) -> Drawn {
        draws(3, self.window, cx).await;
        let drawn = self
            .window
            .update(cx, |_, window, cx| one_frame(window, cx));
        drawn.unwrap()
    }
}

fn one_frame(window: &mut Window, cx: &mut App) -> Drawn {
    ROOM.with_borrow_mut(Vec::clear);
    window.refresh();
    window.draw(cx).clear(cx);
    let all = ROOM.with_borrow(Clone::clone).into_iter();
    all.map(|(name, [whole, _])| (name.to_string(), whole))
        .collect()
}

const SECTIONS: [&str; 9] = [
    "Subthreads",
    "Pull requests",
    "Running",
    "Brief",
    "Memory",
    "Projects",
    "Artifacts",
    "Automations",
    "Context",
];

fn sections(drawn: &Drawn) -> Vec<&str> {
    let mut all: Vec<_> = drawn
        .iter()
        .filter(|(name, _)| SECTIONS.contains(&name.as_str()))
        .collect();
    all.sort_by(|(_, one), (_, other)| one.top().partial_cmp(&other.top()).unwrap());
    let mut names: Vec<_> = all.into_iter().map(|(name, _)| name.as_str()).collect();
    names.dedup();
    names
}

fn rows<'a>(drawn: &'a Drawn, of: &str) -> Vec<&'a str> {
    let names = drawn.iter().map(|(name, _)| name.as_str());
    let mut names: Vec<_> = names.filter(|name| name.starts_with(of)).collect();
    names.dedup();
    names
}

fn has_much(index: &mut Index, thread: ThreadId) {
    let background = (1..=7).map(|at| BackgroundTask {
        id: format!("task-{at}"),
        subject: format!("Watcher {at}"),
        since_ms: None,
        is_left: false,
        helper: None,
    });
    let listed = index.threads.get_mut(&thread).unwrap();
    listed.summary.background = background.collect();
    for at in 1..=6 {
        let id = ArtifactId::made_at(88_000 + at);
        let artifact = ArtifactSummary {
            id,
            kind: ArtifactKind::Widget,
            owner: thread,
            owner_device: None,
            ownership_generation: 0,
            name: format!("Board {at}"),
            icon: None,
            latest_version: 1,
            state_schema_version: 1,
            state_rev: 1,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: at,
            updated_at_ms: at,
            archived_at_ms: None,
        };
        index.artifacts.insert(id, artifact);
    }
}

#[test]
fn a_space_and_its_subthread_have_the_same_sections_but_for_its_documents() {
    let name = "panel::overview::window_tests::a_space_and_its_subthread_have_the_same_sections_but_for_its_documents";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let (space, root, child) = its.does(cx, |shell, _, cx| {
            let index = &shell.hub.read(cx).index;
            let mut spaces = index.spaces.iter();
            let (space, launch) = spaces.find(|(_, its)| its.name == "Launch").unwrap();
            let is_below =
                |its: &ThreadId| index.threads[its].summary.parent == Some(launch.thread_id);
            let child = index.threads.keys().copied().find(is_below).unwrap();
            (*space, launch.thread_id, child)
        });
        its.changes(cx, |index| {
            let listed = index.threads.get_mut(&child).unwrap();
            listed.target = ThreadTarget::Space(space);
        });

        its.opens(root, cx).await;
        its.changes(cx, |index| has_much(index, root));
        let drawn = its.draws(cx).await;
        let all = sections(&drawn);
        let expected = [
            "Subthreads",
            "Running",
            "Brief",
            "Memory",
            "Projects",
            "Artifacts",
        ];
        assert_eq!(all, expected);
        assert_eq!(rows(&drawn, "up-").len(), 5, "and all 7 are behind All 7");
        let tasks = rows(&drawn, "up-");
        assert_eq!(tasks[0], "up-task-1", "a row is known by its task");
        assert_eq!(rows(&drawn, "overview-artifact-row-").len(), 4);
        let left = |name: &str| {
            let mut its = drawn.iter().filter(|(its, _)| its == name);
            its.next().unwrap().1.left()
        };
        assert_eq!(left("Subthreads"), left("Running"));
        assert_eq!(left("Subthreads"), left("Artifacts"));
        assert_eq!(
            left("Details") + px(crate::panel::layout::AROUND),
            left("Subthreads"),
            "the footer's words are on the same edge"
        );

        its.does(cx, |shell, _, cx| {
            shell.side.shows_all_running = true;
            shell.side.artifacts_shown.all = true;
            cx.notify();
        });
        let drawn = its.draws(cx).await;
        assert_eq!(rows(&drawn, "up-").len(), 7);
        assert_eq!(rows(&drawn, "overview-artifact-row-").len(), 6);

        its.opens(child, cx).await;
        its.changes(cx, |index| {
            has_much(index, child);
            index.threads.get_mut(&child).unwrap().target = ThreadTarget::Space(space);
        });
        let drawn = its.draws(cx).await;
        assert_eq!(sections(&drawn), ["Running", "Artifacts"]);
        its.does(cx, |shell, _, _| {
            let asks = shell.side.space_brief.all().next();
            assert!(
                asks.is_none(),
                "a subthread doesn't ask for what it doesn't show"
            );
        });
    });
}

#[test]
fn what_the_index_has_shows_before_the_devices_panels_came() {
    let name =
        "panel::overview::window_tests::what_the_index_has_shows_before_the_devices_panels_came";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let root = its.does(cx, |shell, _, cx| {
            let index = &shell.hub.read(cx).index;
            let mut spaces = index.spaces.values();
            spaces.find(|its| its.name == "Launch").unwrap().thread_id
        });
        its.opens(root, cx).await;
        its.changes(cx, |index| {
            has_much(index, root);
            let listed = index.threads.get_mut(&root).unwrap();
            listed.there.left = vec![Left {
                id: "server".into(),
                name: "Shop".into(),
                port: Some(3000),
                since_ms: None,
            }];
        });
        its.draws(cx).await;

        let shell = its.shell.clone();
        let drawn = its.window.update(cx, |_, window, cx| {
            shell.update(cx, |shell, _| {
                shell.side.panels = LiveQueries::default();
                shell.side.there = Arc::default();
            });
            let drawn = one_frame(window, cx);
            assert!(shell.read(cx).side.panels().here().is_none());
            drawn
        });
        let drawn = drawn.unwrap();
        let expected = [
            "Subthreads",
            "Running",
            "Brief",
            "Memory",
            "Projects",
            "Artifacts",
        ];
        assert_eq!(sections(&drawn), expected);
        assert_eq!(rows(&drawn, "up-")[0], "up-server", "what opens is first");
    });
}

#[test]
fn a_stopped_task_shows_that_it_stops_until_its_gone() {
    let name = "panel::overview::window_tests::a_stopped_task_shows_that_it_stops_until_its_gone";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let thread = its.does(cx, |shell, _, _| shell.side.thread.unwrap());
        its.opens(thread, cx).await;
        its.changes(cx, |index| has_much(index, thread));
        let first = (thread, "task-1".to_owned());
        its.does(cx, |shell, _, cx| {
            shell.stop_task(first.0, first.1.clone(), cx);
            shell.stop_ended(&first, Ended::Refused, cx);
            assert!(shell.side.stopping.is_empty(), "it can be stopped again");
            shell.stop_task(first.0, first.1.clone(), cx);
            shell.stop_ended(&first, Ended::Done, cx);
        });
        its.draws(cx).await;
        its.does(cx, |shell, _, cx| {
            let up = shell.what_is_up(cx);
            let stopping: Vec<_> = up.iter().map(|up| shell.is_stopping(up)).collect();
            assert_eq!(stopping, [true, false, false, false, false, false, false]);
        });

        its.changes(cx, |index| {
            let listed = index.threads.get_mut(&thread).unwrap();
            listed.summary.background.remove(0);
        });
        let drawn = its.draws(cx).await;
        assert_eq!(
            rows(&drawn, "up-")[0],
            "up-task-2",
            "the next row keeps its id"
        );
        its.does(cx, |shell, _, _| assert!(shell.side.stopping.is_empty()));
    });
}

#[test]
fn closing_a_tab_closes_overview_before_the_window() {
    let name = "panel::overview::window_tests::closing_a_tab_closes_overview_before_the_window";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let root = its.does(cx, |shell, _, cx| {
            let index = &shell.hub.read(cx).index;
            let launch = index.spaces.values().find(|its| its.name == "Launch");
            launch.unwrap().thread_id
        });
        for (width, is_tab) in [(1200., false), (1800., true)] {
            its.does(cx, |_, window, _| {
                window.resize(size(px(width), px(800.)));
            });
            draws(3, window, cx).await;
            its.opens(root, cx).await;
            its.does(cx, |shell, window, cx| {
                let shown = shell.shown_split_key(window);
                assert_eq!(shown == Some(&meh_client::tabs::Key::Overview), is_tab);
                assert!(shell.is_overview_open());
                assert!(shell.close_active_tab(window, cx), "Overview closes first");
            });
            draws(3, window, cx).await;
            its.does(cx, |shell, window, cx| {
                assert!(!shell.is_overview_open());
                assert!(!shell.close_active_tab(window, cx), "then the window may");
                let closed = shell.last_tab_closed_at.take();
                assert!(
                    closed.is_some(),
                    "a second press right after keeps the window"
                );
            });
        }
    });
}

fn facts(count: usize) -> Arc<Looked> {
    let rows = (1..=count).map(|at| (format!("Fact {at}"), at.to_string()));
    Arc::new(Looked {
        is: Saw::View(Box::new(View::Facts {
            rows: rows.collect(),
            code: vec![],
        })),
        around: Default::default(),
        from: String::new(),
        as_of: String::new(),
        page: None,
    })
}

#[test]
fn open_details_leave_no_blank_space_and_scroll_past_three_quarters_of_the_panel() {
    let name = "panel::overview::window_tests::open_details_leave_no_blank_space_and_scroll_past_three_quarters_of_the_panel";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let thread = its.does(cx, |shell, window, cx| {
            window.resize(size(px(1800.), px(800.)));
            shell.keep(cx, |kept| kept.details_open = true);
            shell.side.thread.unwrap()
        });
        draws(3, window, cx).await;
        its.opens(thread, cx).await;
        its.draws(cx).await;

        let shell = its.shell.clone();
        let done = its.window.update(cx, |_, window, cx| {
            for (count, is_all_shown) in [(3, true), (60, false)] {
                shell.update(cx, |shell, _| shell.side.info_view = Some(facts(count)));
                let drawn = one_frame(window, cx);
                let (_, card) = drawn.iter().find(|(name, _)| name == "Details").unwrap();
                let side = &shell.read(cx).side;
                let bottom = window.viewport_size().height;
                assert_eq!(card.bottom(), bottom, "nothing blank is below {count}");
                let above = side.overview_scroll.bounds();
                let share = (bottom - above.bottom()) / (bottom - above.top());
                let hidden = side.details_scroll.max_offset().y;
                assert_eq!(hidden == px(0.), is_all_shown, "{hidden} of {count}");
                match is_all_shown {
                    true => assert!(share < 0.75, "{share}"),
                    false => assert!((share - 0.75).abs() < 0.002, "{share}"),
                }
            }
            let scroll = shell.read(cx).side.details_scroll.clone();
            scroll.set_offset(point(px(0.), -scroll.max_offset().y));
            CONTROLS.with_borrow_mut(Vec::clear);
            one_frame(window, cx);
        });
        done.unwrap();
        let controls = CONTROLS.with_borrow(Clone::clone);
        let mut last = controls.iter().rev();
        let last = last.find(|(name, _)| name.starts_with("Device: "));
        let (_, [row, seen]) = last.unwrap();
        assert!(row.bottom() <= seen.bottom(), "the last row can be reached");
    });
}
