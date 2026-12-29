use super::{Asked, Review};
use crate::{
    app_state::Status,
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::{
        Overlay,
        confirmation::{Confirmation, ReadingTime},
        then,
    },
    shell::Shell,
};
use gpui_kit::*;
use meh_client::{
    permissions::{PermissionRow, PermissionStage},
    skills::details::Which,
};
use meh_client_mock::Scenario;
use meh_link::api::{News, permissions::PermissionState};
use meh_proto::id::{PermissionId, ThreadId};
use std::time::{Duration, Instant};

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

fn can_approve(shell: &Shell) -> bool {
    let its = shell.over.as_ref().and_then(Overlay::confirmation);
    its.is_some_and(Confirmation::is_ready)
}

fn can_turn_on(shell: &Shell) -> bool {
    matches!(&shell.over, Some(Overlay::Skill(dialog)) if dialog.is_ready())
}

fn reading(shell: &Shell) -> Option<&ReadingTime> {
    let its = shell.over.as_ref()?.confirmation()?;
    its.read_first.as_ref()
}

#[derive(Clone, Copy, PartialEq)]
enum Shows {
    Dialog,
    Skill,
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
        if self.shows == Shows::Skill && self.is_asking(cx) {
            self.moves_into_a_skill(permission, cx).await;
        }
        permission
    }

    async fn moves_into_a_skill(&self, permission: PermissionId, cx: &mut AsyncApp) {
        self.does(cx, |shell, window, cx| {
            let source = shell.hub.read(cx).index.skill_sources[0].clone();
            let skill = &source.skills[0];
            let of = Which::Shared {
                from: source.from.clone(),
                id: skill.id.clone(),
                name: skill.name.clone(),
            };
            let nothing = then(|_, _, _| {});
            shell.show_skill(of, Some(nothing), window, cx);
        });
        self.waits("the skill's text", cx, |shell, _| can_turn_on(shell))
            .await;
        self.does(cx, |shell, window, cx| {
            shell.starts_review(permission, None, window, cx);
        });
    }

    async fn is_sent(&self, input: PlatformInput, cx: &mut AsyncApp) {
        self.window
            .update(cx, |_, window, cx| window.dispatch_event(input, cx))
            .unwrap();
        draws(2, self.window, cx).await;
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
        self.waits(title, cx, |shell, _| title_of(shell) == Some(title))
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

    fn is_asking(&self, cx: &mut AsyncApp) -> bool {
        self.does(cx, |shell, _, _| shell.over.is_some())
    }

    fn can_approve(&self, cx: &mut AsyncApp) -> bool {
        self.does(cx, |shell, _, _| can_approve(shell))
    }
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
    a_page_opens_the_dialog_and_answers_nothing,
    no_link_opens_the_dialog_or_answers,
    an_answer_from_elsewhere_takes_the_yes_away,
    what_it_cant_draw_gets_no_yes,
    without_the_gateway_theres_no_yes_until_its_back,
);

fn a_held_enter_and_a_click_beside_it_do_nothing_yet(name: &str, shows: Shows) {
    runs(name, shows, async |its, _, cx| {
        let permission = its.reviews("Postgres", cx).await;
        its.shows("Add Postgres?", cx).await;
        let stage = |cx: &mut AsyncApp| its.row(permission, cx).map(|row| row.stage);
        let beside = || {
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(4.), px(4.)),
                click_count: 1,
                ..MouseDownEvent::default()
            })
        };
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
        its.is_sent(beside(), cx).await;
        its.does(cx, |shell, window, cx| shell.a_page_was_pressed(window, cx));
        assert!(its.is_asking(cx), "nobody has read it");
        its.has_read_it(cx);
        its.is_sent(held(), cx).await;
        assert_eq!(stage(cx), Some(PermissionStage::Waiting), "it's still held");
        assert!(its.is_asking(cx));
        its.is_sent(beside(), cx).await;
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
            assert_eq!(its.title(cx).as_deref(), Some("Add Postgres?"), "{key}");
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
        its.waits("it can be read", cx, |shell, _| can_approve(shell))
            .await;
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
        its.waits("its question", cx, |shell, _| can_approve(shell))
            .await;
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
                asked.format += 1;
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
        its.waits("it's back", cx, |shell, _| can_approve(shell))
            .await;

        its.presses("escape", cx).await;
        becomes(Status::Connecting, cx);
        draws(2, window, cx).await;
        let _ = its.reviews("Postgres", cx).await;
        its.waits("it opens without an answer", cx, is_away).await;
        becomes(Status::Online, cx);
        its.waits("it loads by itself", cx, |shell, _| can_approve(shell))
            .await;
    });
}
