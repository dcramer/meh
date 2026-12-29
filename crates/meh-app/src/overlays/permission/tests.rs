use super::Asked;
use crate::{
    app_state::Status,
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::{Overlay, ReadingTime},
    shell::Shell,
};
use gpui_kit::*;
use meh_client::{
    mock::Scenario,
    permissions::{PermissionRow, PermissionStage},
};
use meh_link::api::{News, permissions::PermissionState};
use meh_proto::id::{PermissionId, ThreadId};
use std::{
    prelude::v1::test,
    time::{Duration, Instant},
};

const YES: &str = "overlays::permission::tests::only_a_second_look_says_yes_to_a_changed_request";
const PAGE: &str = "overlays::permission::tests::a_page_opens_the_dialog_and_answers_nothing";
const LINK: &str = "overlays::permission::tests::no_link_opens_the_dialog_or_answers";
const ELSEWHERE: &str = "overlays::permission::tests::an_answer_from_elsewhere_takes_the_yes_away";
const NEWER: &str = "overlays::permission::tests::what_it_cant_draw_gets_no_yes";
const AWAY: &str = "overlays::permission::tests::without_the_gateway_theres_no_yes_until_its_back";
const READ: Duration = Duration::from_millis(700);
const IS_STILL_READING: Duration = Duration::from_secs(3600);

fn title_of(shell: &Shell) -> Option<&str> {
    match &shell.over {
        Some(Overlay::Dialog(dialog)) => dialog.question.as_ref().map(|it| it.title.as_str()),
        _ => None,
    }
}

fn can_approve(shell: &Shell) -> bool {
    matches!(&shell.over, Some(Overlay::Dialog(dialog)) if dialog.is_ready())
}

fn reading(shell: &Shell) -> Option<&ReadingTime> {
    match &shell.over {
        Some(Overlay::Dialog(dialog)) => dialog.read_first.as_ref(),
        _ => None,
    }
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
        permission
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

#[test]
fn only_a_second_look_says_yes_to_a_changed_request() {
    runs_in_a_window(YES, Scenario::Permissions, async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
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
            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                panic!("it's open");
            };
            assert!(dialog.just_opened(), "you came back, and it isn't drawn");
        });
        draws(2, window, cx).await;
        its.has_read_it(cx);
        its.presses("enter", cx).await;
        its.waits("it closes", cx, |shell, _| shell.over.is_none())
            .await;
        assert_ne!(stage(cx), Some(PermissionStage::Waiting));
    });
}

#[test]
fn a_page_opens_the_dialog_and_answers_nothing() {
    runs_in_a_window(PAGE, Scenario::Permissions, async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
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

#[test]
fn no_link_opens_the_dialog_or_answers() {
    runs_in_a_window(LINK, Scenario::Permissions, async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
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

#[test]
fn an_answer_from_elsewhere_takes_the_yes_away() {
    runs_in_a_window(
        ELSEWHERE,
        Scenario::Permissions,
        async |shell, window, cx| {
            let its = Its { shell, window };
            draws(2, window, cx).await;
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
                its.does(cx, |shell, _, _| match &shell.over {
                    Some(Overlay::Dialog(dialog)) => match &dialog.review.as_ref()?.asked {
                        Asked::Over { words, .. } => Some(words.clone()),
                        _ => None,
                    },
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
        },
    );
}

#[test]
fn what_it_cant_draw_gets_no_yes() {
    runs_in_a_window(NEWER, Scenario::Permissions, async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
        let _ = its.reviews("Mail", cx).await;
        assert!(!its.is_asking(cx), "the row has no Review");
        let permission = its.reviews("Postgres", cx).await;
        its.shows("Add Postgres?", cx).await;
        its.does(cx, |shell, _, _| {
            let Some(Overlay::Dialog(dialog)) = &mut shell.over else {
                panic!("it's open");
            };
            let review = dialog.review.as_mut().unwrap();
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

#[test]
fn without_the_gateway_theres_no_yes_until_its_back() {
    runs_in_a_window(AWAY, Scenario::Permissions, async |shell, window, cx| {
        let its = Its { shell, window };
        draws(2, window, cx).await;
        let becomes = |status: Status, cx: &mut AsyncApp| {
            its.does(cx, |shell, _, cx| {
                shell.hub.update(cx, |hub, cx| {
                    hub.status = status;
                    cx.notify();
                });
            });
        };
        let is_away = |shell: &Shell, _: &App| match &shell.over {
            Some(Overlay::Dialog(dialog)) => {
                let review = dialog.review.as_ref().unwrap();
                matches!(review.asked, Asked::Away) && dialog.trouble.is_some()
            }
            _ => false,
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
