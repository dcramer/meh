use super::{Asked, Dialog, Review};
use crate::{
    app_state::Status,
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::{
        Overlay,
        confirmation::{Confirmation, ReadingTime},
    },
    shell::Shell,
};
use gpui_kit::*;
use meh_client::{
    link::Since,
    permissions::{PermissionRow, PermissionStage},
};
use meh_client_mock::Scenario;
use meh_link::api::{
    News, ThreadNews,
    permissions::{FORMAT, PermissionQuestion, PermissionRequest, PermissionState},
};
use meh_proto::{
    event::EventKind,
    id::{PermissionId, ThreadId},
};
use std::{
    prelude::v1::test,
    time::{Duration, Instant},
};

const READ: Duration = Duration::from_millis(700);
const IS_STILL_READING: Duration = Duration::from_secs(3600);

fn title_of(shell: &Shell) -> Option<&str> {
    match shell.over.as_ref()? {
        Overlay::Dialog(dialog) => dialog.question.as_ref().map(|it| it.title.as_str()),
        Overlay::Skill(_) => match &review(shell)?.asked {
            Asked::Shown(asked) => Some(&asked.question.title),
            _ => None,
        },
        _ => None,
    }
}

fn review(shell: &Shell) -> Option<&Review> {
    shell.over.as_ref()?.confirmation()?.review.as_ref()
}

fn can_approve(shell: &Shell, cx: &App) -> bool {
    match &shell.over {
        Some(Overlay::Skill(dialog)) => dialog.is_ready(cx),
        Some(over) => over.confirmation().is_some_and(Confirmation::is_ready),
        None => false,
    }
}

fn is_drawn(shell: &Shell) -> bool {
    reading(shell).is_some_and(|its| its.drawn.get().is_some())
}

fn reading(shell: &Shell) -> Option<&ReadingTime> {
    let its = shell.over.as_ref()?.confirmation()?;
    its.read_first.as_ref()
}

#[derive(Clone, Copy)]
enum Shows {
    Dialog,
    Skill,
}

impl Shows {
    fn button(self) -> &'static str {
        match self {
            Self::Dialog => "Add",
            Self::Skill => "Turn on",
        }
    }

    fn words(self, words: &str) -> &str {
        match (self, words) {
            (Self::Dialog, _) => words,
            (Self::Skill, "Postgres") => "Turn on release-notes from",
            (Self::Skill, "Warehouse") => "Turn on triage from",
            (Self::Skill, "Calendar") => "Turn on look-closely from",
            (Self::Skill, "Everything") => "Turn on check-everything from",
            (Self::Skill, "Add Postgres?") => "Turn on release-notes from acme/skills?",
            (Self::Skill, "Add Warehouse?") => "Turn on triage from acme/skills?",
            (Self::Skill, "Replace Warehouse?") => "Turn on changelog from acme/skills?",
            (Self::Skill, _) => words,
        }
    }
}

struct Its {
    shell: Entity<Shell>,
    window: AnyWindowHandle,
    shows: Shows,
}

fn runs(
    name: &str,
    shows: Shows,
    test: impl AsyncFnOnce(Its, AnyWindowHandle, &mut AsyncApp) + 'static,
) {
    runs_in_a_window(
        name,
        Scenario::Permissions,
        async move |shell, window, cx| {
            let its = Its {
                shell,
                window,
                shows,
            };
            draws(2, window, cx).await;
            test(its, window, cx).await;
        },
    );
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

    fn request(&self, name: &str, cx: &mut AsyncApp) -> (ThreadId, PermissionId) {
        let name = self.shows.words(name);
        self.does(cx, |shell, _, cx| {
            let index = &shell.hub.read(cx).index;
            let mut all = index.permissions.iter();
            let found = all.find(|(_, its)| its.title.contains(name));
            found
                .map(|(id, its)| (its.thread, *id))
                .expect("it's there")
        })
    }

    async fn reviews(&self, name: &str, cx: &mut AsyncApp) -> PermissionId {
        let (thread, permission) = self.request(name, cx);
        self.does(cx, |shell, window, cx| {
            shell.review_permission(thread, permission, window, cx);
        });
        permission
    }

    fn button(&self, name: &str, cx: &mut AsyncApp) -> Point<Pixels> {
        use crate::ui_inspector::CONTROLS;
        let found = self.window.update(cx, |_, window, cx| {
            CONTROLS.with_borrow_mut(Vec::clear);
            window.refresh();
            window.draw(cx).clear(cx);
            CONTROLS.with_borrow(|all| {
                let mut all = all.iter().rev();
                all.find(|(label, _)| label.as_ref() == name)
                    .map(|(_, [whole, _])| whole.center())
            })
        });
        found.unwrap().expect("the button is drawn")
    }

    async fn is_sent(&self, input: PlatformInput, cx: &mut AsyncApp) {
        self.window
            .update(cx, |_, window, cx| window.dispatch_event(input, cx))
            .unwrap();
        draws(2, self.window, cx).await;
    }

    async fn clicks_while(&self, activations: &[bool], window: AnyWindowHandle, cx: &mut AsyncApp) {
        let position = self.button(self.shows.button(), cx);
        self.is_pressed_at(position, activations, window, cx).await;
        self.is_released_at(position, cx).await;
    }

    async fn is_pressed_at(
        &self,
        position: Point<Pixels>,
        activations: &[bool],
        window: AnyWindowHandle,
        cx: &mut AsyncApp,
    ) {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..MouseDownEvent::default()
        };
        self.is_sent(PlatformInput::MouseDown(down), cx).await;
        for is_active in activations {
            self.does(cx, |shell, _, cx| {
                shell.follow_activation(*is_active);
                cx.notify();
            });
            draws(2, window, cx).await;
        }
    }

    async fn is_released_at(&self, position: Point<Pixels>, cx: &mut AsyncApp) {
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..MouseUpEvent::default()
        };
        self.is_sent(PlatformInput::MouseUp(up), cx).await;
    }

    fn row(&self, permission: PermissionId, cx: &mut AsyncApp) -> Option<PermissionRow> {
        self.does(cx, |shell, _, cx| {
            shell.hub.read(cx).board.permission(permission)
        })
    }

    async fn waits(&self, what: &str, cx: &mut AsyncApp, is: impl Fn(&Shell, &App) -> bool) {
        let shell = self.shell.clone();
        until(cx, what, |cx| is(shell.read(cx), cx).then_some(())).await;
        draws(2, self.window, cx).await;
    }

    async fn shows(&self, title: &str, cx: &mut AsyncApp) {
        let title = self.shows.words(title);
        self.waits(title, cx, |shell, _| {
            title_of(shell) == Some(title) && is_drawn(shell)
        })
        .await;
    }

    fn title(&self, cx: &mut AsyncApp) -> Option<String> {
        self.does(cx, |shell, _, _| title_of(shell).map(str::to_owned))
    }

    fn has_read_it(&self, cx: &mut AsyncApp) {
        self.drew_it_at(Instant::now().checked_sub(READ).unwrap(), cx);
    }

    fn is_reading_it(&self, cx: &mut AsyncApp) {
        self.drew_it_at(Instant::now() + IS_STILL_READING, cx);
    }

    fn drew_it_at(&self, at: Instant, cx: &mut AsyncApp) {
        self.does(cx, |shell, _, _| {
            let reading = reading(shell).expect("it has to be read");
            assert!(reading.drawn.get().is_some(), "it's drawn");
            reading.drawn.set(Some(at));
        });
    }

    async fn presses(&self, key: &'static str, cx: &mut AsyncApp) {
        let pressed = Keystroke::parse(key).unwrap();
        self.does(cx, |shell, _, _| {
            shell
                .prompt_enter_guard
                .release_enter(Instant::now().checked_sub(READ).unwrap());
        });
        self.window
            .update(cx, |_, window, cx| window.dispatch_keystroke(pressed, cx))
            .unwrap();
        draws(2, self.window, cx).await;
    }

    async fn types(&self, key: &'static str, cx: &mut AsyncApp) {
        self.presses(key, cx).await;
        let keystroke = Keystroke::parse(key).unwrap();
        self.is_sent(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx)
            .await;
    }

    fn is_asking(&self, cx: &mut AsyncApp) -> bool {
        self.does(cx, |shell, _, _| shell.over.is_some())
    }

    fn can_approve(&self, cx: &mut AsyncApp) -> bool {
        self.does(cx, |shell, _, cx| can_approve(shell, cx))
    }
}

fn click_beside() -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: point(px(4.), px(4.)),
        click_count: 1,
        ..MouseDownEvent::default()
    })
}

macro_rules! in_both_dialogs {
    ($($test:ident),* $(,)?) => {
        mod dialog {
            use std::prelude::v1::test;
            $(#[test]
            fn $test() {
                let name = concat!("overlays::permission::tests::dialog::", stringify!($test));
                super::$test(name, super::Shows::Dialog);
            })*
        }

        mod skill {
            use std::prelude::v1::test;
            $(#[test]
            fn $test() {
                let name = concat!("overlays::permission::tests::skill::", stringify!($test));
                super::$test(name, super::Shows::Skill);
            })*
        }
    };
}

in_both_dialogs!(
    only_a_second_look_says_yes_to_a_changed_request,
    a_held_enter_and_a_click_beside_it_do_nothing_yet,
    ctrl_enter_respects_reading_time_and_held_repeat,
    a_page_opens_the_dialog_and_answers_nothing,
    no_link_opens_the_dialog_or_answers,
    an_answer_from_elsewhere_takes_the_yes_away,
    what_it_cant_draw_gets_no_yes,
    without_the_gateway_theres_no_yes_until_its_back,
    the_click_that_brings_the_window_back_says_yes,
    a_click_says_yes_however_often_the_window_is_activated,
);

fn ctrl_enter_respects_reading_time_and_held_repeat(name: &str, shows: Shows) {
    runs(name, shows, async |its, _, cx| {
        let permission = its.reviews("Postgres", cx).await;
        its.shows("Add Postgres?", cx).await;
        let stage = |cx: &mut AsyncApp| its.row(permission, cx).map(|row| row.stage);
        let ctrl_enter = |is_held| {
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("ctrl-enter").unwrap(),
                is_held,
                prefer_character_input: false,
            })
        };

        its.is_reading_it(cx);
        its.does(cx, |shell, _, _| {
            shell
                .prompt_enter_guard
                .release_enter(Instant::now().checked_sub(READ).unwrap());
        });
        its.is_sent(ctrl_enter(false), cx).await;
        assert_eq!(stage(cx), Some(PermissionStage::Waiting), "it's too soon");
        assert!(its.is_asking(cx));

        its.has_read_it(cx);
        its.is_sent(ctrl_enter(true), cx).await;
        assert_eq!(stage(cx), Some(PermissionStage::Waiting), "it's held");
        assert!(its.is_asking(cx));
        assert!(its.can_approve(cx), "it's held");

        its.presses("ctrl-enter", cx).await;
        its.waits("it closes", cx, |shell, _| shell.over.is_none())
            .await;
        assert_ne!(stage(cx), Some(PermissionStage::Waiting));
    });
}

fn a_held_enter_and_a_click_beside_it_do_nothing_yet(name: &str, shows: Shows) {
    runs(name, shows, async |its, _, cx| {
        let permission = its.reviews("Postgres", cx).await;
        its.shows("Add Postgres?", cx).await;
        let stage = |cx: &mut AsyncApp| its.row(permission, cx).map(|row| row.stage);
        let held = || {
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
                is_held: true,
                prefer_character_input: false,
            })
        };
        let stays_down = |cx: &mut AsyncApp| {
            its.does(cx, |shell, _, _| {
                let still_down = Instant::now() + IS_STILL_READING;
                shell.prompt_enter_guard.mark_held(still_down);
            });
        };
        its.has_read_it(cx);
        stays_down(cx);
        its.is_sent(held(), cx).await;
        assert_eq!(stage(cx), Some(PermissionStage::Waiting), "it's held");
        assert!(its.is_asking(cx));

        its.is_reading_it(cx);
        stays_down(cx);
        its.is_sent(click_beside(), cx).await;
        its.does(cx, |shell, window, cx| shell.a_page_was_pressed(window, cx));
        assert!(its.is_asking(cx), "nobody has read it");
        its.has_read_it(cx);
        its.is_sent(held(), cx).await;
        assert_eq!(stage(cx), Some(PermissionStage::Waiting), "it's still held");
        assert!(its.is_asking(cx));
        its.is_sent(click_beside(), cx).await;
        assert!(!its.is_asking(cx), "it closes once it's read");
        assert_eq!(stage(cx), Some(PermissionStage::Waiting));
    });
}

fn only_a_second_look_says_yes_to_a_changed_request(name: &str, shows: Shows) {
    runs(name, shows, async |its, window, cx| {
        let permission = its.reviews("Warehouse", cx).await;
        assert!(!its.can_approve(cx), "it isn't loaded");
        let stage = |cx: &mut AsyncApp| its.row(permission, cx).map(|row| row.stage);
        its.shows("Add Warehouse?", cx).await;
        its.is_reading_it(cx);
        its.presses("enter", cx).await;
        assert_eq!(stage(cx), Some(PermissionStage::Waiting), "it's too soon");

        its.has_read_it(cx);
        let before = Instant::now();
        its.presses("enter", cx).await;
        its.shows("Replace Warehouse?", cx).await;
        let starts_over = its.does(cx, |shell, _, _| reading(shell).unwrap().drawn.get());
        assert!(starts_over.unwrap() >= before, "it's new");
        its.is_reading_it(cx);
        its.presses("enter", cx).await;
        assert_eq!(stage(cx), Some(PermissionStage::Waiting), "it's too soon");
        assert!(its.is_asking(cx));

        its.has_read_it(cx);
        its.does(cx, |shell, _, _| {
            shell.has_to_be_read_again();
            assert!(
                shell.has_just_opened_over(),
                "you came back, and it isn't drawn"
            );
        });
        draws(2, window, cx).await;
        its.has_read_it(cx);
        its.presses("enter", cx).await;
        its.waits("it closes", cx, |shell, _| shell.over.is_none())
            .await;
        assert_ne!(stage(cx), Some(PermissionStage::Waiting));
    });
}

fn the_click_that_brings_the_window_back_says_yes(name: &str, shows: Shows) {
    runs(name, shows, async |its, window, cx| {
        its.does(cx, |shell, _, _| shell.follow_activation(true));
        let permission = its.reviews("Postgres", cx).await;
        its.shows("Add Postgres?", cx).await;
        let stage = |cx: &mut AsyncApp| its.row(permission, cx).map(|row| row.stage);

        its.is_reading_it(cx);
        its.does(cx, |shell, _, _| shell.follow_activation(false));
        its.has_read_it(cx);
        let button = its.button(its.shows.button(), cx);
        its.is_pressed_at(button, &[true], window, cx).await;
        its.has_read_it(cx);
        its.is_released_at(button, cx).await;
        let waits = Some(PermissionStage::Waiting);
        assert_eq!(stage(cx), waits, "it wasn't read before");
        assert!(
            its.can_approve(cx),
            "it wasn't read before, so nothing was sent"
        );

        its.has_read_it(cx);
        its.does(cx, |shell, _, _| shell.follow_activation(false));
        its.clicks_while(&[true], window, cx).await;
        its.waits("it closes", cx, |shell, _| shell.over.is_none())
            .await;
        assert_ne!(stage(cx), waits);
    });
}

fn a_click_says_yes_however_often_the_window_is_activated(name: &str, shows: Shows) {
    runs(name, shows, async |its, window, cx| {
        its.does(cx, |shell, _, _| shell.follow_activation(true));
        for (name, title, activations) in [
            ("Postgres", "Add Postgres?", &[true, true][..]),
            ("Calendar", "Add Calendar?", &[false, true, false, true][..]),
        ] {
            let permission = its.reviews(name, cx).await;
            its.waits(title, cx, |shell, _| {
                is_drawn(shell) && title_of(shell).is_some()
            })
            .await;
            let stage = |cx: &mut AsyncApp| its.row(permission, cx).map(|row| row.stage);
            its.has_read_it(cx);
            its.clicks_while(activations, window, cx).await;
            its.waits("it's answered", cx, move |shell, cx| {
                let row = shell.hub.read(cx).board.permission(permission);
                row.is_none_or(|row| row.stage != PermissionStage::Waiting)
            })
            .await;
            assert_ne!(stage(cx), Some(PermissionStage::Waiting));
            its.does(cx, |shell, window, cx| shell.dismiss(window, cx));
        }
    });
}

fn a_page_opens_the_dialog_and_answers_nothing(name: &str, shows: Shows) {
    runs(name, shows, async |its, window, cx| {
        let permission = its.reviews("Postgres", cx).await;
        its.shows("Add Postgres?", cx).await;
        its.has_read_it(cx);
        let (thread, other) = its.request("Calendar", cx);
        for key in ["Enter", " ", "Escape"] {
            its.does(cx, |shell, window, cx| {
                let source = crate::page_keys::KeySource::Conversation(thread);
                shell.key_from_page(source, key, Modifiers::default(), window, cx);
                shell.review_permission(thread, other, window, cx);
            });
            draws(3, window, cx).await;
            let title = its.shows.words("Add Postgres?");
            assert_eq!(its.title(cx).as_deref(), Some(title), "{key}");
        }
        let row = its.row(permission, cx).unwrap();
        assert_eq!(row.stage, PermissionStage::Waiting);
        its.presses("escape", cx).await;
        assert!(!its.is_asking(cx));
        assert!(
            its.row(permission, cx).unwrap().can_review,
            "it still waits"
        );
    });
}

fn no_link_opens_the_dialog_or_answers(name: &str, shows: Shows) {
    runs(name, shows, async |its, window, cx| {
        let (thread, permission) = its.request("Postgres", cx);
        let to_thread = meh_client::link_to(thread);
        let links = [
            to_thread.clone(),
            format!("{to_thread}?permission={permission}"),
            format!("{to_thread}/permissions/{permission}/approve"),
            format!("meh://permission/{permission}"),
            format!("meh://permissions/{permission}/approve"),
            "meh://extension/postgres".to_owned(),
        ];
        for is_open in [false, true] {
            for link in &links {
                if is_open {
                    its.reviews("Postgres", cx).await;
                    its.shows("Add Postgres?", cx).await;
                    its.has_read_it(cx);
                }
                its.does(cx, |shell, window, cx| shell.open_link(link, window, cx));
                draws(2, window, cx).await;
                let row = its.row(permission, cx).unwrap();
                assert_eq!(row.stage, PermissionStage::Waiting, "{link}");
                assert!(row.can_review, "{link}");
                if !is_open {
                    assert!(!its.is_asking(cx), "{link}");
                } else if its.is_asking(cx) {
                    its.presses("escape", cx).await;
                }
            }
        }
    });
}

fn an_answer_from_elsewhere_takes_the_yes_away(name: &str, shows: Shows) {
    runs(name, shows, async |its, window, cx| {
        let permission = its.reviews("Postgres", cx).await;
        its.shows("Add Postgres?", cx).await;
        its.has_read_it(cx);
        let says = |state: Option<PermissionState>, cx: &mut AsyncApp| {
            its.does(cx, |shell, _, cx| {
                shell.hub.update(cx, |hub, cx| {
                    let mut request = hub.index.permissions.get(&permission).cloned();
                    request = state.zip(request).map(|(state, request)| {
                        meh_link::api::permissions::PermissionRequest { state, ..request }
                    });
                    let request = request.map(Box::new);
                    let news = News::Permission {
                        permission,
                        request,
                    };
                    hub.board.index.beneath(|index| index.apply(news));
                    cx.notify();
                });
            });
        };
        says(Some(PermissionState::Approved), cx);
        draws(3, window, cx).await;
        assert!(its.is_asking(cx), "it stays, so you see why");
        assert!(!its.can_approve(cx));
        its.presses("enter", cx).await;
        let stage = its.row(permission, cx).unwrap().stage;
        assert_eq!(stage, PermissionStage::Approved);

        says(Some(PermissionState::Waiting), cx);
        its.shows("Add Postgres?", cx).await;
        its.waits("it can be read", cx, can_approve).await;
        let words = |cx: &mut AsyncApp| {
            its.does(cx, |shell, _, _| match &review(shell)?.asked {
                Asked::Over { words, .. } => Some(words.clone()),
                _ => None,
            })
        };
        says(Some(PermissionState::Done), cx);
        draws(3, window, cx).await;
        let ended = words(cx).expect("it's over");
        assert_ne!(ended, super::IS_ANSWERED);
        says(None, cx);
        draws(3, window, cx).await;
        assert_eq!(words(cx), Some(ended), "it still says how that went");

        its.presses("escape", cx).await;
        let permission = its.reviews("Everything", cx).await;
        its.waits("its question", cx, can_approve).await;
        its.does(cx, |shell, _, cx| {
            shell.hub.update(cx, |hub, cx| {
                let request = None;
                let news = News::Permission {
                    permission,
                    request,
                };
                hub.board.index.beneath(|index| index.apply(news));
                cx.notify();
            });
        });
        draws(3, window, cx).await;
        assert_eq!(words(cx).as_deref(), Some(super::IS_ANSWERED));
    });
}

fn what_it_cant_draw_gets_no_yes(name: &str, shows: Shows) {
    runs(name, shows, async |its, _, cx| {
        let _ = its.reviews("Mail", cx).await;
        assert!(!its.is_asking(cx), "the row has no Review");
        let permission = its.reviews("Postgres", cx).await;
        its.shows("Add Postgres?", cx).await;
        its.does(cx, |shell, _, _| {
            let dialog = shell.over.as_mut().and_then(Overlay::confirmation_mut);
            let review = dialog.unwrap().review.as_mut().unwrap();
            if let Asked::Shown(asked) = &mut review.asked {
                asked.format = FORMAT + 1;
            }
        });
        its.has_read_it(cx);
        assert!(!its.can_approve(cx));
        its.presses("enter", cx).await;
        let row = its.row(permission, cx).unwrap();
        assert_eq!(row.stage, PermissionStage::Waiting);
    });
}

fn without_the_gateway_theres_no_yes_until_its_back(name: &str, shows: Shows) {
    runs(name, shows, async |its, window, cx| {
        let becomes = |status: Status, cx: &mut AsyncApp| {
            its.does(cx, |shell, _, cx| {
                shell.hub.update(cx, |hub, cx| {
                    hub.status = status;
                    cx.notify();
                });
            });
        };
        let is_away = |shell: &Shell, _: &App| {
            let its = shell.over.as_ref().and_then(Overlay::confirmation);
            let is_away = matches!(review(shell).unwrap().asked, Asked::Away);
            is_away && its.is_some_and(|its| its.trouble.is_some())
        };
        let permission = its.reviews("Postgres", cx).await;
        its.shows("Add Postgres?", cx).await;
        for status in [
            Status::Connecting,
            Status::Offline("gone".into()),
            Status::TooOld,
        ] {
            becomes(status, cx);
            its.waits("it's away", cx, is_away).await;
            its.has_read_it(cx);
            assert!(!its.can_approve(cx));
            its.presses("enter", cx).await;
            let row = its.row(permission, cx).unwrap();
            assert_eq!(row.stage, PermissionStage::Waiting);
        }
        becomes(Status::Online, cx);
        its.waits("it's back", cx, can_approve).await;

        its.presses("escape", cx).await;
        becomes(Status::Connecting, cx);
        draws(2, window, cx).await;
        let _ = its.reviews("Postgres", cx).await;
        its.waits("it opens without an answer", cx, is_away).await;
        becomes(Status::Online, cx);
        its.waits("it loads by itself", cx, can_approve).await;
    });
}

fn runs_skills(test: &str, does: impl AsyncFnOnce(Its, AnyWindowHandle, &mut AsyncApp) + 'static) {
    let name = format!("overlays::permission::tests::{test}");
    runs(&name, Shows::Dialog, does);
}

fn leaves_out(shell: &Shell) -> Vec<&str> {
    let left = review(shell).into_iter().flat_map(|its| &its.leaves_out);
    left.map(|id| &**id).collect()
}

fn list(shell: &Shell) -> Option<&Dialog> {
    match &shell.over {
        Some(Overlay::Dialog(dialog)) => Some(dialog),
        _ => None,
    }
}

const SEVERAL: &str = "Turn on skills from acme/skills?";

#[test]
fn a_yes_leaves_out_exactly_what_isnt_ticked() {
    runs_skills(
        "a_yes_leaves_out_exactly_what_isnt_ticked",
        async |its, _, cx| {
            let permission = its.reviews("Turn on 4 skills", cx).await;
            its.shows(SEVERAL, cx).await;
            its.has_read_it(cx);
            let (thread, _) = its.request("Turn on 4 skills", cx);
            let mut follows = its.does(cx, |shell, _, cx| {
                let link = shell.link(cx).unwrap();
                link.follow_thread(thread, Since::Start)
            });
            let ticks = |ids: &[&str], cx: &mut AsyncApp| {
                its.does(cx, |shell, _, cx| {
                    ids.iter().for_each(|id| shell.ticks_requested(id, cx));
                });
            };
            ticks(&["release-notes", "changelog", "triage", "db-migrate"], cx);
            assert!(!its.can_approve(cx), "nothing is ticked");
            its.presses("enter", cx).await;
            its.does(cx, |shell, window, cx| shell.agree(window, cx));
            its.does(cx, |shell, window, cx| shell.answer_review(window, cx));
            let waits = its.does(cx, |shell, _, _| list(shell).unwrap().confirmation.waits);
            assert!(!waits, "nothing was sent");
            let stage = its.row(permission, cx).unwrap().stage;
            assert_eq!(stage, PermissionStage::Waiting);

            ticks(&["changelog", "triage", "db-migrate"], cx);
            its.does(cx, |shell, window, cx| shell.list_focus.focus(window, cx));
            for key in ["tab", "tab", "space"] {
                its.types(key, cx).await;
            }
            let left = its.does(cx, |shell, _, _| leaves_out(shell).join(" "));
            assert_eq!(left, "", "the first box is ticked from the keyboard");
            its.does(cx, |shell, window, cx| shell.list_focus.focus(window, cx));
            ticks(&["release-notes", "triage"], cx);
            let left = its.does(cx, |shell, _, _| leaves_out(shell).join(" "));
            assert_eq!(left, "release-notes triage");
            its.presses("enter", cx).await;
            its.waits("it closes", cx, |shell, _| shell.over.is_none())
                .await;
            let says = loop {
                let news = follows.news.recv().await.expect("it goes on");
                if let ThreadNews::Event { event } = news
                    && let EventKind::Note { text, .. } = event.kind
                    && text.starts_with("You")
                {
                    break text;
                }
            };
            assert_eq!(
                says,
                "You turned on changelog and db-migrate from acme/skills"
            );
        },
    );
}

#[test]
fn reading_one_keeps_the_ticks_and_the_place_and_is_no_yes() {
    runs_skills(
        "reading_one_keeps_the_ticks_and_the_place_and_is_no_yes",
        async |its, window, cx| {
            let permission = its.reviews("Turn on 20 skills", cx).await;
            its.shows(SEVERAL, cx).await;
            let place = point(px(0.), px(-120.));
            its.does(cx, |shell, _, cx| {
                shell.ticks_requested("changelog", cx);
                list(shell).unwrap().scroll.set_offset(place);
            });
            draws(2, window, cx).await;
            for way in ["button", "escape", "beside", "page"] {
                its.has_read_it(cx);
                its.does(cx, |shell, window, cx| shell.list_focus.focus(window, cx));
                its.types("tab", cx).await;
                its.types("enter", cx).await;
                its.waits(
                    "the skill's text",
                    cx,
                    |shell, cx| matches!(&shell.over, Some(Overlay::Skill(its)) if its.is_ready(cx)),
                )
                .await;
                its.presses("enter", cx).await;
                its.does(cx, |shell, window, cx| {
                    assert!(list(shell).is_none(), "Enter does nothing here");
                    shell.turn_open_skill_on(window, cx);
                    match way {
                        "button" => {
                            shell.dismiss(window, cx);
                        }
                        "page" => {
                            shell.a_page_was_pressed(window, cx);
                        }
                        _ => {}
                    }
                });
                match way {
                    "escape" => {
                        let pressed = Keystroke::parse("escape").unwrap();
                        its.does(cx, |shell, _, _| {
                            shell
                                .prompt_enter_guard
                                .release_enter(Instant::now().checked_sub(READ).unwrap());
                        });
                        window
                            .update(cx, |_, window, cx| window.dispatch_keystroke(pressed, cx))
                            .unwrap();
                    }
                    "beside" => {
                        window
                            .update(cx, |_, window, cx| {
                                window.dispatch_event(click_beside(), cx)
                            })
                            .unwrap();
                    }
                    _ => {}
                }
                its.does(cx, |shell, _, _| {
                    assert!(list(shell).is_some(), "{way}");
                    assert!(
                        shell.blocks_prompt_enter(),
                        "Enter may still be down ({way})"
                    );
                });
                draws(2, window, cx).await;
                its.does(cx, |shell, _, _| {
                    let list = list(shell).expect(way);
                    assert_eq!(list.scroll.offset(), place, "{way}");
                    assert_eq!(leaves_out(shell), ["changelog"], "{way}");
                });
                let stage = its.row(permission, cx).unwrap().stage;
                assert_eq!(stage, PermissionStage::Waiting, "{way}");
            }
        },
    );
}

#[test]
fn a_change_opens_the_dialog_that_fits_and_has_to_be_read_again() {
    runs_skills(
        "a_change_opens_the_dialog_that_fits_and_has_to_be_read_again",
        async |its, _, cx| {
            let permission = its.reviews("Turn on 3 skills", cx).await;
            its.shows(SEVERAL, cx).await;
            its.does(cx, |shell, _, cx| shell.ticks_requested("triage", cx));
            its.has_read_it(cx);
            let before = Instant::now();
            its.presses("enter", cx).await;
            its.shows("Turn on changelog from acme/skills?", cx).await;
            let starts =
                |cx: &mut AsyncApp| its.does(cx, |shell, _, _| reading(shell).unwrap().drawn.get());
            assert!(starts(cx).unwrap() >= before, "it's new");
            its.does(cx, |shell, _, _| {
                let Some(Overlay::Skill(its)) = &shell.over else {
                    panic!("one skill opens its own dialog");
                };
                assert_eq!(its.of.name(), "changelog");
                assert!(its.confirmation.trouble.is_some(), "it says why");
                assert!(leaves_out(shell).is_empty());
            });

            its.has_read_it(cx);
            let before = Instant::now();
            its.presses("enter", cx).await;
            its.shows(SEVERAL, cx).await;
            assert!(starts(cx).unwrap() >= before, "it's new again");
            its.is_reading_it(cx);
            its.presses("enter", cx).await;
            its.does(cx, |shell, _, _| {
                assert!(list(shell).is_some(), "several are a list");
                assert!(leaves_out(shell).is_empty(), "all are ticked");
            });
            let stage = its.row(permission, cx).unwrap().stage;
            assert_eq!(stage, PermissionStage::Waiting);
        },
    );
}

#[test]
fn an_end_while_you_read_one_brings_the_list_back() {
    runs_skills(
        "an_end_while_you_read_one_brings_the_list_back",
        async |its, window, cx| {
            let permission = its.reviews("Turn on 4 skills", cx).await;
            its.shows(SEVERAL, cx).await;
            its.does(cx, |shell, window, cx| {
                shell.reads_one_requested("triage", window, cx);
                assert!(list(shell).is_none());
                shell.hub.update(cx, |hub, cx| {
                    let request = None;
                    let news = News::Permission {
                        permission,
                        request,
                    };
                    hub.board.index.beneath(|index| index.apply(news));
                    cx.notify();
                });
            });
            draws(3, window, cx).await;
            its.does(cx, |shell, window, cx| {
                assert!(list(shell).unwrap().confirmation.is_over());
                shell.reads_one_requested("triage", window, cx);
                assert!(list(shell).is_some(), "there's nothing to read anymore");
                shell.ticks_requested("triage", cx);
                assert!(leaves_out(shell).is_empty());
            });
        },
    );
}

#[test]
fn theres_no_yes_until_the_text_is_there() {
    runs_skills(
        "theres_no_yes_until_the_text_is_there",
        async |its, _, cx| {
            let permission = its.reviews("Turn on draw-charts", cx).await;
            its.waits("it can't be read", cx, |shell, _| {
                review(shell).is_some_and(Review::has_failed)
            })
            .await;
            let agree = its.does(cx, |shell, _, _| {
                let its = shell.over.as_ref().and_then(Overlay::confirmation);
                its.unwrap().agree("Turn on".into())
            });
            assert_eq!(agree.as_deref(), Some("Try again"));
            its.has_read_it(cx);
            its.presses("enter", cx).await;
            its.shows("Turn on draw-charts from acme/skills?", cx).await;
            let is_waiting = |cx: &mut AsyncApp| {
                let row = its.row(permission, cx).unwrap();
                assert_eq!(row.stage, PermissionStage::Waiting);
            };
            is_waiting(cx);
            its.does(cx, |shell, window, cx| {
                let Asked::Shown(asked) = &review(shell).unwrap().asked else {
                    panic!("it's shown");
                };
                let question = asked.question.clone();
                let hash = "another".into();
                let asked = PermissionQuestion {
                    question,
                    hash,
                    ..**asked
                };
                shell.shows_question(asked, window, cx);
                reading(shell)
                    .unwrap()
                    .drawn
                    .set(Instant::now().checked_sub(READ));
                assert!(!can_approve(shell, cx), "its text is on its way");
                shell.turn_open_skill_on(window, cx);
                let its = shell.over.as_ref().and_then(Overlay::confirmation);
                assert!(!its.unwrap().waits, "nothing was sent");
            });
            is_waiting(cx);
        },
    );
}

fn becomes(shell: &Shell, title: &str, permission: PermissionId, cx: &mut Context<Shell>) {
    shell.hub.update(cx, |hub, cx| {
        let request = hub.index.permissions.get(&permission).cloned();
        let request = request.map(|request| {
            Box::new(PermissionRequest {
                title: title.into(),
                ..request
            })
        });
        let news = News::Permission {
            permission,
            request,
        };
        hub.board.index.beneath(|index| index.apply(news));
        cx.notify();
    });
}

#[test]
fn a_request_that_changes_while_it_waits_is_looked_at_again() {
    runs_skills(
        "a_request_that_changes_while_it_waits_is_looked_at_again",
        async |its, window, cx| {
            let permission = its.reviews("Turn on 4 skills", cx).await;
            its.shows(SEVERAL, cx).await;
            let asked = its.does(cx, |shell, window, cx| {
                shell.ticks_requested("changelog", cx);
                let Asked::Shown(asked) = &review(shell).unwrap().asked else {
                    panic!("it's shown");
                };
                let asked = (**asked).clone();
                shell.reads_one_requested("triage", window, cx);
                assert!(list(shell).is_none());
                becomes(shell, "Turn on skills?", permission, cx);
                asked
            });
            draws(3, window, cx).await;
            its.waits("the list", cx, can_approve).await;
            its.does(cx, |shell, _, _| {
                assert!(list(shell).is_some());
                assert_eq!(leaves_out(shell), ["changelog"], "it asks the same");
            });
            draws(2, window, cx).await;
            its.does(cx, |shell, window, cx| shell.list_focus.focus(window, cx));
            its.types("tab", cx).await;
            its.has_read_it(cx);
            let before = Instant::now();
            its.does(cx, |shell, window, cx| {
                assert!(!shell.list_focus.is_focused(window), "a row has it");
                becomes(shell, "Turn on them?", permission, cx);
            });
            draws(3, window, cx).await;
            its.waits("it's back", cx, can_approve).await;
            its.does(cx, |shell, window, cx| {
                assert!(!shell.list_focus.is_focused(window), "it still has it");
                let starts_over = reading(shell).unwrap().drawn.get();
                assert!(starts_over.unwrap() >= before, "it's to be read again");
                let hash = "another".into();
                shell.shows_question(PermissionQuestion { hash, ..asked }, window, cx);
                assert!(leaves_out(shell).is_empty());
                let trouble = &list(shell).unwrap().confirmation.trouble;
                assert_eq!(trouble.as_deref(), Some(super::HAS_CHANGED));
                assert!(shell.has_just_opened_over());
            });
        },
    );
}

#[test]
fn approving_a_connector_that_needs_sign_in_transitions_to_step_2_and_closes_once_signed_in() {
    use meh_link::{
        api::{
            News,
            connectors::{ConnectorState, WayIn},
            permissions::{AwaitedAuth, AwaitedSignIn},
        },
        shared::{Connector, McpServer, ProjectScope, ToolOwner},
    };
    use meh_proto::id::ConnectorId;

    runs(
        "approving_a_connector_that_needs_sign_in_transitions_to_step_2",
        Shows::Dialog,
        async |its, window, cx| {
            let permission = its.reviews("Postgres", cx).await;
            its.shows("Add Postgres?", cx).await;
            its.has_read_it(cx);

            let connector = ConnectorId::made_at(99);
            let owner = ToolOwner::Connector(connector);
            let thread = its.does(cx, |shell, _, cx| {
                shell.hub.read(cx).index.permissions[&permission].thread
            });

            its.does(cx, |shell, window, cx| {
                let opened = shell
                    .over
                    .as_ref()
                    .and_then(Overlay::confirmation)
                    .unwrap()
                    .opened;
                if let Some(conf) = shell.confirmation_of_review(opened) {
                    if let Some(rev) = &mut conf.review {
                        rev.asked = Asked::CarryingOut { saw_approved: true };
                    }
                    conf.waits = true;
                }
                shell.hub.update(cx, |hub, cx| {
                    let mut state = hub.board.index.state.clone();
                    state.connectors.insert(
                        connector,
                        Connector {
                            name: "Fal".into(),
                            server: McpServer::Http {
                                url: "https://mcp.fal.ai/mcp-relay".into(),
                                secrets: Default::default(),
                                sign_in: true,
                            },
                            used_in: ProjectScope::default(),
                        },
                    );
                    hub.board.index.beneath(|index| {
                        index.apply(News::AwaitedSignIns {
                            thread,
                            awaited: vec![AwaitedSignIn {
                                whose: owner,
                                permission: Some(permission),
                                needs: AwaitedAuth::SignIn,
                            }],
                        });
                        index.state = state;
                        index.apply(News::Permission {
                            permission,
                            request: None,
                        });
                    });
                    cx.notify();
                });
                shell.follow_review(window, cx);
            });
            draws(2, window, cx).await;

            its.does(cx, |shell, _, _| {
                let rev = review(shell).expect("dialog stayed open for step 2");
                let step = rev.connect_step().expect("transitioned to connect step");
                assert_eq!(step.title(), "Sign in to Fal");
                assert_eq!(step.button(), "Sign in");
                assert!(
                    !shell.has_just_opened_over(),
                    "step 2 should be clickable at once"
                );
            });

            its.does(cx, |shell, window, cx| {
                shell.hub.update(cx, |hub, cx| {
                    hub.board.index.beneath(|index| {
                        index.apply(News::Connector {
                            connector,
                            state: Some(Box::new(ConnectorState {
                                way_in: WayIn::SignedIn {
                                    who: None,
                                    since_ms: Some(1),
                                },
                                ..ConnectorState::default()
                            })),
                        });
                        index.apply(News::AwaitedSignIns {
                            thread,
                            awaited: vec![],
                        });
                    });
                    cx.notify();
                });
                shell.follow_review(window, cx);
            });
            draws(2, window, cx).await;
            its.does(cx, |shell, _, _| {
                assert!(shell.over.is_none(), "dialog auto-closed once signed in");
            });
        },
    );
}

#[test]
fn extension_tool_dialog_shows_tone_badge_target_artifact_and_not_now_declines_while_esc_dismisses()
{
    use meh_link::api::permissions::QuestionTone;

    runs(
        "extension_tool_dialog_tone_badge_and_not_now_vs_esc",
        Shows::Dialog,
        async |its, window, cx| {
            let publish_perm = its.reviews("Weekly Metrics", cx).await;
            let row = its.row(publish_perm, cx).expect("publish row");
            assert!(
                row.target_artifact.is_some(),
                "publish row carries target_artifact for Open artifact button"
            );
            its.shows("Make 'Weekly Metrics' public", cx).await;
            its.does(cx, |shell, _, _| {
                let Overlay::Dialog(dialog) = shell.over.as_ref().expect("dialog open") else {
                    panic!("expected dialog overlay");
                };
                let q = dialog.question.as_ref().expect("question loaded");
                assert_eq!(q.tone, Some(QuestionTone::Caution));
                assert_eq!(q.badge_icon.as_deref(), Some("globe"));
            });
            its.has_read_it(cx);
            its.presses("escape", cx).await;
            assert!(!its.is_asking(cx));
            assert_eq!(
                its.row(publish_perm, cx).map(|r| r.stage),
                Some(PermissionStage::Waiting),
                "Esc must dismiss without declining"
            );

            let danger_perm = its.reviews("Q3 Revenue Dashboard", cx).await;
            its.shows("Unpublish 'Q3 Revenue Dashboard'?", cx).await;
            its.does(cx, |shell, window, cx| {
                let Overlay::Dialog(dialog) = shell.over.as_ref().expect("dialog open") else {
                    panic!("expected dialog overlay");
                };
                let q = dialog.question.as_ref().expect("question loaded");
                assert_eq!(q.tone, Some(QuestionTone::Danger));
                assert_eq!(q.badge_icon.as_deref(), Some("trash"));
                let drawn = crate::question::DrawnQuestion::of(q, None, window, cx);
                assert!(drawn.is_danger, "danger tone sets is_danger for red CTA");
                assert_eq!(
                    drawn.badge,
                    Some(("trash".to_owned(), crate::ui::dialog::BadgeTone::Danger))
                );
            });

            its.is_reading_it(cx);
            its.presses("enter", cx).await;
            assert_eq!(
                its.row(danger_perm, cx).map(|r| r.stage),
                Some(PermissionStage::Waiting),
                "600ms reading guard blocks premature approval"
            );
            assert!(its.is_asking(cx));

            its.has_read_it(cx);
            its.does(cx, |shell, window, cx| shell.decline_review(window, cx));
            draws(2, window, cx).await;
            assert!(!its.is_asking(cx));
            assert_ne!(
                its.row(danger_perm, cx).map(|r| r.stage),
                Some(PermissionStage::Waiting),
                "Not now must decline the permission"
            );
        },
    );
}
