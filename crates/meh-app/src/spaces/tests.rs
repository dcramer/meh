use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::Overlay,
    setup::Step,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
    drafts::Of,
    tabs::{SpacePanel, Tab},
};
use meh_client_mock::Scenario;
use meh_link::{
    api::{SpaceSummary, family, settings::Change, threads::ArchiveThread},
    shared::limits::LimitChange,
};
use meh_proto::id::{SpaceId, ThreadId};
use std::prelude::v1::test;

const ITS_NAME: &str = "spaces::tests::a_space_is_made_begun_and_deleted_from_the_window";

struct Its {
    shell: Entity<Shell>,
    window: AnyWindowHandle,
}

fn named(shell: &Shell, name: &str, cx: &App) -> Option<(SpaceId, SpaceSummary)> {
    let spaces = &shell.hub.read(cx).index.spaces;
    let its = spaces.iter().find(|(_, its)| its.name == name)?;
    Some((*its.0, its.1.clone()))
}

impl Its {
    async fn spaces(&self, on: bool, cx: &mut AsyncApp) {
        self.does(cx, |shell, _, cx| {
            shell.change(
                Change::Advanced {
                    limit: LimitChange::Spaces(on),
                    from: None,
                },
                cx,
            );
        });
        self.waits("Spaces setting", cx, |shell, cx| {
            shell.hub.read(cx).index.state.advanced.spaces == on
        })
        .await;
    }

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

    async fn waits(&self, what: &str, cx: &mut AsyncApp, is: impl Fn(&Shell, &App) -> bool) {
        let shell = self.shell.clone();
        until(cx, what, |cx| is(shell.read(cx), cx).then_some(())).await;
        draws(2, self.window, cx).await;
    }

    async fn opens(&self, name: &str, cx: &mut AsyncApp) -> (SpaceId, ThreadId) {
        let (space, its) = self.does(cx, |shell, _, cx| named(shell, name, cx).unwrap());
        self.does(cx, |shell, window, cx| {
            shell.go(At::Thread(its.thread_id), window, cx)
        });
        draws(2, self.window, cx).await;
        (space, its.thread_id)
    }

    async fn presses(&self, key: &'static str, cx: &mut AsyncApp) {
        let keystroke = Keystroke::parse(key).unwrap();
        let past = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(1))
            .unwrap();
        self.does(cx, |shell, _, _| {
            shell.prompt_enter_guard.release_enter(past);
        });
        let input = PlatformInput::KeyDown(KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        });
        self.window
            .update(cx, |_, window, cx| window.dispatch_event(input, cx))
            .unwrap();
        draws(2, self.window, cx).await;
    }

    async fn draws_every_panel(&self, cx: &mut AsyncApp) {
        for panel in [
            SpacePanel::Brief,
            SpacePanel::Memory,
            SpacePanel::Files,
            SpacePanel::Settings,
        ] {
            for in_tab in [false, true] {
                self.does(cx, |shell, window, cx| {
                    let thread = shell.side.thread.unwrap();
                    shell.open_tab_in(thread, Tab::space(panel), in_tab, window, cx);
                });
                draws(3, self.window, cx).await;
            }
        }
    }
}

#[test]
fn switching_spaces_off_and_on_keeps_threads_and_tabs() {
    let name = "spaces::tests::switching_spaces_off_and_on_keeps_threads_and_tabs";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let (_, home) = its.opens("Home", cx).await;
        its.spaces(false, cx).await;
        its.does(cx, |shell, window, cx| {
            assert!(matches!(shell.at, At::New(_)));
            assert_eq!(named(shell, "Home", cx).unwrap().1.thread_id, home);
            shell.go(At::Thread(home), window, cx);
            shell.new_space(window, cx);
            assert!(matches!(shell.at, At::New(_)) && shell.setup.is_none());
        });
        its.spaces(true, cx).await;
        its.does(cx, |shell, window, cx| shell.new_space(window, cx));
        its.spaces(false, cx).await;
        its.does(cx, |shell, _, _| assert!(shell.setup.is_none()));
        its.does(cx, |shell, window, cx| {
            shell.show_jump(window, cx);
            let Some(Overlay::List(list)) = &shell.over else {
                panic!("Jump is open");
            };
            list.field.as_ref().unwrap().update(cx, |field, cx| {
                field.set_value("boiler", window, cx);
            });
            shell.search_typed(cx);
        });
        its.waits("search without Spaces", cx, |shell, _| {
            let Some(Overlay::List(list)) = &shell.over else {
                return false;
            };
            list.search.as_ref().is_some_and(|search| search.is_done())
        })
        .await;
        let finds_home = |shell: &Shell, cx: &App| {
            shell
                .jump_lines("boiler", cx)
                .iter()
                .any(|line| line.title == "Home")
        };
        its.does(cx, |shell, _, cx| assert!(!finds_home(shell, cx)));
        its.spaces(true, cx).await;
        its.waits("a message from Home", cx, finds_home).await;
        its.does(cx, |shell, window, cx| {
            shell.leave_over(window, cx);
        });
        let (_, launch) = its.opens("Launch", cx).await;
        let child = its.does(cx, |shell, window, cx| {
            let child = family(&shell.hub.read(cx).index.threads, launch)[0];
            shell.go(At::Thread(child), window, cx);
            child
        });
        its.spaces(false, cx).await;
        its.does(cx, |shell, window, cx| {
            assert_eq!(shell.at, At::Thread(child));
            shell.new_thread(window, cx);
        });
        its.spaces(true, cx).await;
        its.does(cx, |shell, _, cx| {
            let tabs = shell.tabs_of_thread(launch, shell.hub.read(cx)).unwrap();
            assert!(tabs.has_subthread(child));
        });
    });
}

#[test]
fn a_space_is_made_begun_and_deleted_from_the_window() {
    runs_in_a_window(ITS_NAME, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        for name in ["Home", "Pantry", "Old laptop"] {
            its.opens(name, cx).await;
            its.draws_every_panel(cx).await;
            let is_unavailable = its.does(cx, |shell, _, cx| shell.why_unavailable(cx).is_some());
            assert_eq!(is_unavailable, name == "Old laptop");
        }

        its.does(cx, |shell, window, cx| shell.new_space(window, cx));
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("it asks about a new space");
            };
            let form = creating.form.clone();
            form.update(cx, |form, cx| form.types("Garden", "Water it.", window, cx));
            shell.create_space(window, cx);
        });
        its.waits("the new space", cx, |shell, cx| {
            let made = named(shell, "Garden", cx);
            made.is_some_and(|(_, its)| shell.at == At::Thread(its.thread_id))
        })
        .await;
        let is_closed = its.does(cx, |shell, _, _| shell.setup.is_none());
        assert!(is_closed);

        its.draws_every_panel(cx).await;
        its.does(cx, |shell, window, cx| {
            assert!(shell.space_to_start(cx).is_some(), "it hasn't begun");
            assert!(!shell.profile_lines(cx).is_empty(), "you pick who runs it");
            let At::Thread(thread) = shell.at else {
                panic!("the space is open");
            };
            shell.hub.update(cx, |hub, cx| {
                hub.types(&Of::Thread(thread), "Plan the beds", cx)
            });
            shell
                .composer
                .field
                .update(cx, |field, cx| field.set_value("Plan the beds", window, cx));
            shell.send(window, cx);
        });
        its.waits("its first message", cx, |shell, cx| {
            named(shell, "Garden", cx).is_some_and(|(_, its)| its.has_begun)
        })
        .await;
        let is_begun = its.does(cx, |shell, _, cx| shell.space_to_start(cx).is_none());
        assert!(is_begun);

        let (_, pantry) = its.opens("Pantry", cx).await;
        its.does(cx, |shell, window, cx| {
            shell.put_away(ArchiveThread { thread: pantry }, window, cx);
            assert!(matches!(shell.at, At::New(_)), "you leave what you archive");
        });

        let (launch, thread) = its.opens("Launch", cx).await;
        let below = its.does(cx, |shell, window, cx| {
            let below = family(&shell.hub.read(cx).index.threads, thread);
            shell.delete_space(launch, window, cx);
            below
        });
        assert!(!below.is_empty());
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                panic!("it asks first");
            };
            let option = dialog.option.as_ref().expect("it has subthreads");
            assert!(!option.is_on(), "they stay unless you say so");
            shell.agree(window, cx);
        });
        its.waits("it's gone", cx, |shell, cx| {
            named(shell, "Launch", cx).is_none() && shell.at != At::Thread(thread)
        })
        .await;
        its.does(cx, |shell, _, cx| {
            let threads = &shell.hub.read(cx).index.threads;
            assert!(below.iter().all(|id| threads.contains_key(id)));
        });
    });
}

#[test]
fn ctrl_enter_submits_dialogs() {
    let name = "spaces::tests::ctrl_enter_submits_dialogs";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };

        its.does(cx, |shell, window, cx| shell.new_space(window, cx));
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("new space dialog is open");
            };
            let form = creating.form.clone();
            form.update(cx, |form, cx| {
                form.types("Workshop", "Line one", window, cx);
                form.focus_brief(window, cx);
            });
        });
        draws(2, window, cx).await;

        its.presses("enter", cx).await;
        its.does(cx, |shell, _, cx| {
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("plain enter in brief must not submit new space");
            };
            assert!(creating.form.read(cx).brief_value(cx).contains('\n'));
        });

        its.presses("ctrl-enter", cx).await;
        its.waits("new space created with ctrl-enter", cx, |shell, cx| {
            shell.setup.is_none()
                && named(shell, "Workshop", cx)
                    .is_some_and(|(_, summary)| shell.at == At::Thread(summary.thread_id))
        })
        .await;

        let (workshop, _) = its.does(cx, |shell, _, cx| named(shell, "Workshop", cx).unwrap());
        its.does(cx, |shell, window, cx| {
            shell.rename_space(workshop, "Workshop", window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            let Some(Overlay::Dialog(dialog)) = &shell.over else {
                panic!("rename dialog is open");
            };
            let field = dialog.field.clone().unwrap();
            field.update(cx, |field, cx| {
                field.set_value("Studio".to_owned(), window, cx);
                field.focus(window, cx);
            });
        });
        draws(2, window, cx).await;
        its.presses("ctrl-enter", cx).await;
        its.waits("renamed space with ctrl-enter", cx, |shell, cx| {
            shell.over.is_none() && named(shell, "Studio", cx).is_some()
        })
        .await;

        its.does(cx, |shell, window, cx| {
            shell.delete_space(workshop, window, cx);
        });
        draws(2, window, cx).await;
        its.presses("enter", cx).await;
        its.does(cx, |shell, _, _| {
            assert!(
                matches!(shell.over, Some(Overlay::Dialog(_))),
                "plain enter must not confirm removal"
            );
        });
        its.presses("ctrl-enter", cx).await;
        its.waits("deleted space with ctrl-enter", cx, |shell, cx| {
            shell.over.is_none() && named(shell, "Studio", cx).is_none()
        })
        .await;

        its.does(cx, |shell, window, cx| {
            shell.new_space(window, cx);
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("new space dialog is open");
            };
            let form = creating.form.clone();
            form.update(cx, |form, cx| form.types("Attic", "", window, cx));
            let unmounted = cx.focus_handle();
            unmounted.focus(window, cx);
        });
        draws(2, window, cx).await;
        its.presses("ctrl-enter", cx).await;
        its.waits(
            "new space submitted after unmounted focus recovered",
            cx,
            |shell, cx| {
                shell.setup.is_none()
                    && named(shell, "Attic", cx)
                        .is_some_and(|(_, summary)| shell.at == At::Thread(summary.thread_id))
            },
        )
        .await;
    });
}
