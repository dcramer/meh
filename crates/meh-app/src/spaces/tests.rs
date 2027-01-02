use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::Overlay,
    setup::Step,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::tabs::Pane;
use meh_client::{
    drafts::Of,
    spaces::{self, promote_draft, promoted_space_name},
    tabs::{Key, SpacePanel, Tab},
};
use meh_client_mock::Scenario;
use meh_link::{
    api::{Listed, SpaceSummary, family, threads::ArchiveThread},
    shared::ChatRoom,
};
use meh_proto::{
    event::Archived,
    id::{ChatId, ProfileId, SpaceId, ThreadId},
    thread::{Summary, ThreadTarget},
};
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
fn a_space_is_made_begun_and_deleted_from_the_window() {
    runs_in_a_window(ITS_NAME, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        for name in ["Home", "Pantry", "Old laptop"] {
            its.opens(name, cx).await;
            its.draws_every_panel(cx).await;
            let is_unavailable = its.does(cx, |shell, _, cx| {
                shell.why_unavailable(Pane::Main, cx).is_some()
            });
            assert_eq!(is_unavailable, name == "Old laptop");
        }

        its.does(cx, |shell, window, cx| shell.new_space(window, cx));
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("it asks about a new space");
            };
            let form = creating.form.clone();
            form.update(cx, |form, cx| form.types("Garden", window, cx));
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
            assert!(
                shell.space_to_start(Pane::Main, cx).is_some(),
                "it hasn't begun"
            );
            assert!(
                !shell.profile_lines(Pane::Main, cx).is_empty(),
                "you pick who runs it"
            );
            let At::Thread(thread) = shell.at else {
                panic!("the space is open");
            };
            shell.hub.update(cx, |hub, cx| {
                hub.types(&Of::Thread(thread), "Plan the beds", cx)
            });
            shell
                .composer
                .field_for_test()
                .update(cx, |field, cx| field.set_value("Plan the beds", window, cx));
            shell.send(Pane::Main, window, cx);
        });
        its.waits("its first message", cx, |shell, cx| {
            named(shell, "Garden", cx).is_some_and(|(_, its)| its.has_begun)
        })
        .await;
        let is_begun = its.does(cx, |shell, _, cx| {
            shell.space_to_start(Pane::Main, cx).is_none()
        });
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
                form.types("Workshop", window, cx);
                form.focus_name(window, cx);
            });
        });
        draws(2, window, cx).await;

        its.presses("ctrl-enter", cx).await;
        its.waits("new space created with ctrl-enter", cx, |shell, cx| {
            shell.setup.is_none()
                && named(shell, "Workshop", cx)
                    .is_some_and(|(_, summary)| shell.at == At::Thread(summary.thread_id))
        })
        .await;

        let (workshop, _) = its.does(cx, |shell, _, cx| named(shell, "Workshop", cx).unwrap());
        its.does(cx, |shell, window, cx| {
            shell.rename_space(workshop, window, cx);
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
            form.update(cx, |form, cx| form.types("Attic", window, cx));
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

#[test]
fn overview_follows_space_documents_and_opens_settings_from_menu_path() {
    let name = "spaces::tests::overview_follows_space_documents_and_opens_settings_from_menu_path";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let (home_space, home_thread) = its.opens("Home", cx).await;
        its.does(cx, |shell, window, cx| shell.show_overview(window, cx));
        its.waits("space brief and memory on overview", cx, |shell, _| {
            let has_brief = shell
                .side
                .space_brief
                .all()
                .next()
                .and_then(|live| live.now().here().cloned())
                .is_some();
            let has_memory = shell
                .side
                .space_memory
                .all()
                .next()
                .and_then(|live| live.now().here().cloned())
                .is_some();
            has_brief && has_memory
        })
        .await;
        its.does(cx, |shell, _, cx| {
            let home = &shell.hub.read(cx).index.spaces[&home_space];
            assert!(!spaces::panels(home).contains(&SpacePanel::Settings));
            assert!(shell.side.space_brief_preview.is_some());
            assert!(shell.side.space_memory_preview.is_some());
        });
        let (brief_id, memory_id) = its.does(cx, |shell, _, _| {
            (
                shell
                    .side
                    .space_brief_preview
                    .as_ref()
                    .unwrap()
                    .view
                    .entity_id(),
                shell
                    .side
                    .space_memory_preview
                    .as_ref()
                    .unwrap()
                    .view
                    .entity_id(),
            )
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, _, _| {
            assert_eq!(
                shell
                    .side
                    .space_brief_preview
                    .as_ref()
                    .unwrap()
                    .view
                    .entity_id(),
                brief_id
            );
            assert_eq!(
                shell
                    .side
                    .space_memory_preview
                    .as_ref()
                    .unwrap()
                    .view
                    .entity_id(),
                memory_id
            );
        });
        let open_key = |shell: &Shell| shell.side.tabs.split_active_key().cloned();
        its.does(cx, |shell, window, cx| {
            shell.open_space_document(SpacePanel::Memory, false, false, window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            assert_eq!(open_key(shell), Some(Key::Space(SpacePanel::Memory)));
            shell.open_space_document(SpacePanel::Memory, true, false, window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            shell.open_space_document(SpacePanel::Brief, true, false, window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            assert_eq!(open_key(shell), Some(Key::Space(SpacePanel::Brief)));
            shell.show_space_settings(home_space, window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            assert_eq!(shell.at, At::Thread(home_thread));
            assert_eq!(open_key(shell), Some(Key::Space(SpacePanel::Settings)));
            shell.new_thread(window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, _, _| {
            assert!(shell.side.space_brief.all().next().is_none());
            assert!(shell.side.space_memory.all().next().is_none());
            assert!(shell.side.space_brief_preview.is_none());
            assert!(shell.side.space_memory_preview.is_none());
        });
    });
}

#[test]
fn space_overview_opens_files_panel_and_navigates_linked_projects() {
    let name = "spaces::tests::space_overview_opens_files_panel_and_navigates_linked_projects";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };

        let (research_space, research_thread) = its.opens("Research", cx).await;
        its.does(cx, |shell, window, cx| {
            shell.show_overview(window, cx);
            let research = &shell.hub.read(cx).index.spaces[&research_space];
            assert!(!research.has_begun);
            assert!(spaces::panels(research).contains(&SpacePanel::Files));
            shell.open_tab_in(
                research_thread,
                Tab::space(SpacePanel::Files),
                false,
                window,
                cx,
            );
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, _, _| {
            let key = shell.side.tabs.split_active_key().cloned();
            assert_eq!(key, Some(Key::Space(SpacePanel::Files)));
        });

        let (launch_space, launch_thread) = its.opens("Launch", cx).await;
        its.does(cx, |shell, window, cx| shell.show_overview(window, cx));
        draws(2, window, cx).await;
        let first_project = its.does(cx, |shell, _, cx| {
            let index = &shell.hub.read(cx).index;
            let launch = &index.spaces[&launch_space];
            assert!(launch.has_begun);
            assert!(spaces::panels(launch).contains(&SpacePanel::Files));
            let linked = spaces::linked_projects(index, launch);
            assert_eq!(linked.len(), 2);
            linked[0].0
        });
        its.does(cx, |shell, window, cx| {
            shell.open_space_files(Some("shopping.md".into()), false, window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            let key = shell.side.tabs.split_active_key().cloned();
            assert_eq!(key, Some(Key::Space(SpacePanel::Files)));
            let card_id =
                meh_client::cards::CardId::new(launch_thread, Key::Space(SpacePanel::Files));
            let state = shell.cards.get(&card_id).unwrap().state(cx);
            assert_eq!(state, serde_json::json!({ "path": "shopping.md" }));
            shell.open_space_files(Some(String::new()), false, window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            let card_id =
                meh_client::cards::CardId::new(launch_thread, Key::Space(SpacePanel::Files));
            let state = shell.cards.get(&card_id).unwrap().state(cx);
            assert_eq!(state, serde_json::Value::Null);
            shell.go(At::Project(first_project), window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, _, _| {
            assert_eq!(shell.at, At::Project(first_project));
        });

        let project_thread = its.does(cx, |shell, _, cx| {
            *shell
                .hub
                .read(cx)
                .index
                .threads
                .iter()
                .find(|(_, listed)| {
                    listed.target.space().is_none() && listed.summary.parent.is_none()
                })
                .unwrap()
                .0
        });
        its.does(cx, |shell, window, cx| {
            shell.go(At::Thread(project_thread), window, cx);
            shell.show_overview(window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, _, _| {
            assert!(shell.side.space_brief.all().next().is_none());
            assert!(shell.side.space_memory.all().next().is_none());
        });
    });
}

fn summary_named(title: &str) -> Summary {
    meh_testing::thread_summary(title, ProfileId::made_at(1), 1)
}

#[test]
fn promote_to_space_menu_prefill_and_seeded_draft() {
    let name = "spaces::tests::promote_to_space_menu_prefill_and_seeded_draft";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };

        let menu_titles =
            |shell: &mut Shell, thread: ThreadId, window: &mut Window, cx: &mut Context<Shell>| {
                shell.show_thread_menu(thread, point(px(20.), px(20.)), window, cx);
                let titles: Vec<String> =
                    shell.lines(cx).into_iter().map(|line| line.title).collect();
                shell.leave_over(window, cx);
                titles
            };

        let (
            project_thread,
            project_id,
            project_title,
            subthread,
            archived_thread,
            space_thread,
            chat_thread,
            expired_thread,
        ) = its.does(cx, |shell, _, cx| {
            let mut chat_thread = ThreadId::made_at(9_999_001);
            let mut expired_thread = ThreadId::made_at(9_999_002);
            let (
                project_thread,
                project_id,
                project_title,
                subthread,
                archived_thread,
                space_thread,
            ) = {
                let index = &shell.hub.read(cx).index;
                let (&project_thread, project_listed) = index
                    .threads
                    .iter()
                    .find(|(_, l)| {
                        l.summary.archived.is_none()
                            && !l.summary.has_expired()
                            && l.summary.parent.is_none()
                            && l.target.project().is_some()
                    })
                    .expect("open top-level project thread");
                let project_id = project_listed.target.project().unwrap();
                let project_title = project_listed.summary.title.clone();
                let (&subthread, _) = index
                    .threads
                    .iter()
                    .find(|(_, l)| l.summary.parent.is_some())
                    .expect("subthread");
                let (&archived_thread, _) = index
                    .threads
                    .iter()
                    .find(|(_, l)| l.summary.archived.is_some() && l.target.project().is_some())
                    .expect("archived thread");
                let space_thread = index.spaces.values().next().expect("space").thread_id;
                (
                    project_thread,
                    project_id,
                    project_title,
                    subthread,
                    archived_thread,
                    space_thread,
                )
            };
            shell.hub.update(cx, |hub, cx| {
                let worker = *hub.index.workers.keys().next().unwrap();
                let chat_id = ChatId::made_at(9_999_000);
                chat_thread = ThreadId::made_at(9_999_001);
                expired_thread = ThreadId::made_at(9_999_002);
                let summary = summary_named("Architecture scratchpad");
                let mut expired = summary_named("Expired work");
                expired.expired_at_ms = Some(1);
                hub.board.index.beneath(|index| {
                    index.state.chats.insert(chat_id, ChatRoom::default());
                    index.threads.insert(
                        chat_thread,
                        Listed::new(worker, ThreadTarget::Chat(chat_id), summary),
                    );
                    index.threads.insert(
                        expired_thread,
                        Listed::new(worker, ThreadTarget::Project(project_id), expired),
                    );
                });
                cx.notify();
            });
            (
                project_thread,
                project_id,
                project_title,
                subthread,
                archived_thread,
                space_thread,
                chat_thread,
                expired_thread,
            )
        });

        its.does(cx, |shell, window, cx| {
            assert!(
                menu_titles(shell, project_thread, window, cx)
                    .iter()
                    .any(|t| t == "Promote to Space…"),
                "shown for open top-level project thread"
            );
            assert!(
                menu_titles(shell, chat_thread, window, cx)
                    .iter()
                    .any(|t| t == "Promote to Space…"),
                "shown for open top-level standalone chat"
            );
            assert!(
                !menu_titles(shell, subthread, window, cx)
                    .iter()
                    .any(|t| t == "Promote to Space…"),
                "hidden for subthreads"
            );
            assert!(
                !menu_titles(shell, archived_thread, window, cx)
                    .iter()
                    .any(|t| t == "Promote to Space…"),
                "hidden for archived threads"
            );
            assert!(
                !menu_titles(shell, expired_thread, window, cx)
                    .iter()
                    .any(|t| t == "Promote to Space…"),
                "hidden for expired threads"
            );
            assert!(
                !menu_titles(shell, space_thread, window, cx)
                    .iter()
                    .any(|t| t == "Promote to Space…"),
                "hidden for existing spaces"
            );
        });

        its.does(cx, |shell, window, cx| {
            shell.new_space(window, cx);
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("new space modal should open");
            };
            assert!(
                !creating.form.read(cx).shows_icon(),
                "normal New space omits icon picker"
            );
            shell.setup = None;
        });

        its.does(cx, |shell, window, cx| {
            shell.show_thread_menu(project_thread, point(px(20.), px(20.)), window, cx);
            shell.pick_by_key('s', window, cx);
        });
        draws(2, window, cx).await;

        let expected_project_name = promoted_space_name(&project_title);
        its.does(cx, |shell, window, cx| {
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("promote modal should open");
            };
            assert_eq!(
                creating.promoting.as_ref().map(|p| p.thread),
                Some(project_thread)
            );
            let form = creating.form.read(cx);
            assert!(!form.shows_icon(), "Promote mode omits icon picker");
            assert_eq!(form.name_value(cx), expected_project_name);
            assert_eq!(form.linked_projects(), &[project_id].into());
            let expected_group = shell
                .hub
                .read(cx)
                .index
                .state
                .group_of(ThreadTarget::Project(project_id))
                .cloned()
                .flatten();
            assert_eq!(form.group(), expected_group.as_deref());
            shell.create_space(window, cx);
        });
        let expected_name_wait = expected_project_name.clone();
        its.waits("promoted project space", cx, move |shell, cx| {
            named(shell, &expected_name_wait, cx)
                .is_some_and(|(_, summary)| shell.at == At::Thread(summary.thread_id))
        })
        .await;

        let expected_draft = promote_draft(project_thread, &project_title, true);
        its.does(cx, |shell, window, cx| {
            assert!(shell.setup.is_none());
            let (_, summary) = named(shell, &expected_project_name, cx).unwrap();
            assert!(!summary.has_begun, "must not auto-send a turn");
            assert!(
                shell.space_to_start(Pane::Main, cx).is_some(),
                "space is still unbegun"
            );
            let of = Of::Thread(summary.thread_id);
            assert_eq!(shell.hub.read(cx).drafts().text(&of), expected_draft);
            assert_eq!(shell.composer.value(cx).as_str(), expected_draft);
            assert!(shell.composer.is_focused(window, cx));

            let edited = format!("{expected_draft} Focus on edge cases.");
            shell
                .composer
                .field_for_test()
                .update(cx, |field, cx| field.set_value(edited.clone(), window, cx));
            shell.composer_changed(Pane::Main, cx);
            assert_eq!(shell.hub.read(cx).drafts().text(&of), edited);
            assert!(shell.space_to_start(Pane::Main, cx).is_some());
        });

        its.does(cx, |shell, window, cx| {
            shell.promote_to_space(chat_thread, window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("promote modal for chat should open");
            };
            let form = creating.form.read(cx);
            assert_eq!(form.name_value(cx), "Architecture scratchpad");
            assert!(form.linked_projects().is_empty());
            shell.create_space(window, cx);
        });
        its.waits("promoted chat space", cx, |shell, cx| {
            named(shell, "Architecture scratchpad", cx)
                .is_some_and(|(_, summary)| shell.at == At::Thread(summary.thread_id))
        })
        .await;
        let expected_chat_draft = promote_draft(chat_thread, "Architecture scratchpad", true);
        its.does(cx, |shell, window, cx| {
            let (_, summary) = named(shell, "Architecture scratchpad", cx).unwrap();
            assert!(
                !summary.has_begun,
                "must not auto-send a turn for chat space"
            );
            let of = Of::Thread(summary.thread_id);
            assert_eq!(shell.hub.read(cx).drafts().text(&of), expected_chat_draft);
            assert_eq!(shell.composer.value(cx).as_str(), expected_chat_draft);
            assert!(shell.composer.is_focused(window, cx));
        });

        let deep_thread = its.does(cx, |shell, _, cx| {
            let deep = ThreadId::made_at(9_999_010);
            let child = ThreadId::made_at(9_999_011);
            let grandchild = ThreadId::made_at(9_999_012);
            shell.hub.update(cx, |hub, cx| {
                let worker = *hub.index.workers.keys().next().unwrap();
                let root_summary = summary_named("Deep refactor");
                let mut child_summary = summary_named("Child task");
                child_summary.parent = Some(deep);
                let mut grandchild_summary = summary_named("Archived leaf");
                grandchild_summary.parent = Some(child);
                grandchild_summary.archived = Some(Archived::ByHand);
                hub.board.index.beneath(|index| {
                    index.threads.insert(
                        deep,
                        Listed::new(worker, ThreadTarget::Project(project_id), root_summary),
                    );
                    index.threads.insert(
                        child,
                        Listed::new(worker, ThreadTarget::Project(project_id), child_summary),
                    );
                    index.threads.insert(
                        grandchild,
                        Listed::new(
                            worker,
                            ThreadTarget::Project(project_id),
                            grandchild_summary,
                        ),
                    );
                });
                cx.notify();
            });
            deep
        });
        its.does(cx, |shell, window, cx| {
            shell.promote_to_space(deep_thread, window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, window, cx| {
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("promote modal for deep thread should open");
            };
            assert_eq!(
                creating.promoting.as_ref().map(|p| p.can_adopt),
                Some(false)
            );
            assert!(!creating.form.read(cx).shows_icon());
            shell.create_space(window, cx);
        });
        its.waits("promoted deep space", cx, |shell, cx| {
            named(shell, "Deep refactor", cx)
                .is_some_and(|(_, summary)| shell.at == At::Thread(summary.thread_id))
        })
        .await;
        let expected_deep_draft = promote_draft(deep_thread, "Deep refactor", false);
        its.does(cx, |shell, _, cx| {
            let (_, summary) = named(shell, "Deep refactor", cx).unwrap();
            let of = Of::Thread(summary.thread_id);
            assert_eq!(shell.hub.read(cx).drafts().text(&of), expected_deep_draft);
            assert_eq!(shell.composer.value(cx).as_str(), expected_deep_draft);
        });
    });
}

#[test]
fn a_renamed_space_shows_its_name_at_once_waits_offline_and_goes_back_if_refused() {
    let name = "spaces::tests::a_renamed_space_shows_its_name_at_once_waits_offline_and_goes_back_if_refused";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let (space, thread) = its.opens("Home", cx).await;
        let mock = its.does(cx, |shell, _, cx| shell.hub.read(cx).mock().unwrap());
        let names = move |shell: &Shell, cx: &App| {
            let index = &shell.hub.read(cx).index;
            let title = index.threads[&thread].summary.title.clone();
            [index.spaces[&space].name.clone(), title]
        };
        let renames = async |name: &'static str, cx: &mut AsyncApp| {
            its.does(cx, |shell, window, cx| {
                shell.rename_space(space, window, cx);
            });
            draws(2, window, cx).await;
            its.does(cx, |shell, window, cx| {
                let Some(Overlay::Dialog(dialog)) = &shell.over else {
                    panic!("rename dialog is open");
                };
                let field = dialog.field.clone().unwrap();
                field.update(cx, |field, cx| {
                    field.set_value(name.to_owned(), window, cx);
                    field.focus(window, cx);
                });
            });
            draws(2, window, cx).await;
            its.presses("ctrl-enter", cx).await;
            its.does(cx, |shell, _, cx| names(shell, cx))
        };

        mock.go_offline("unplugged");
        assert_eq!(renames("Studio", cx).await, ["Studio"; 2]);
        mock.go_online();
        its.waits("the gateway has the name", cx, |shell, cx| {
            let hub = shell.hub.read(cx);
            hub.mock().unwrap().space_name(space).as_deref() == Some("Studio")
        })
        .await;
        its.does(cx, |shell, _, cx| {
            assert_eq!(names(shell, cx), ["Studio"; 2]);
        });

        mock.refuse_space_updates(Some("no"));
        renames("Attic", cx).await;
        its.waits("the name from before", cx, |shell, cx| {
            names(shell, cx) == ["Studio"; 2]
                && shell
                    .toasts
                    .has_toast_for_test("Couldn't rename “Studio”", "no")
        })
        .await;
    });
}

#[test]
fn linked_projects_picker_scales_to_100_projects_and_unlinks_chips() {
    let name = "spaces::tests::linked_projects_picker_scales_to_100_projects_and_unlinks_chips";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let (project_42, project_99) = its.does(cx, |shell, _, cx| {
            let mut project_42 = None;
            let mut project_99 = None;
            shell.hub.update(cx, |hub, cx| {
                hub.board.index.beneath(|index| {
                    for n in 1..=100u64 {
                        let id = meh_proto::id::ProjectId::made_at(600_000 + n);
                        if n == 42 {
                            project_42 = Some(id);
                        }
                        if n == 99 {
                            project_99 = Some(id);
                        }
                        index.state.projects.insert(
                            id,
                            meh_link::shared::Project {
                                name: format!("project-{n:03}"),
                                ..meh_link::shared::Project::default()
                            },
                        );
                    }
                });
                cx.notify();
            });
            (project_42.unwrap(), project_99.unwrap())
        });

        its.does(cx, |shell, window, cx| shell.new_space(window, cx));
        draws(2, window, cx).await;

        let form = its.does(cx, |shell, _, _| {
            let Some(Step::Space(creating)) = shell.setup.as_ref().map(|setup| &setup.step) else {
                panic!("new space dialog should be open");
            };
            creating.form.clone()
        });

        its.does(cx, |_, _, cx| {
            form.update(cx, |form, cx| form.open_projects_picker(cx));
        });
        draws(2, window, cx).await;

        its.does(cx, |shell, window, cx| {
            let Some(Overlay::List(list)) = &shell.over else {
                panic!("linked projects picker should be open");
            };
            let field = list
                .field
                .clone()
                .expect("100+ projects must show search field");
            assert_eq!(shell.lines(cx).len(), 6, "unfiltered picker stays bounded");
            field.update(cx, |field, cx| {
                field.set_value("project-042".to_owned(), window, cx);
            });
        });
        draws(2, window, cx).await;

        its.does(cx, |shell, window, cx| {
            let titles: Vec<String> = shell.lines(cx).into_iter().map(|l| l.title).collect();
            assert_eq!(titles, vec!["project-042"]);
            shell.take_choice(window, cx);
            let Some(Overlay::List(list)) = &shell.over else {
                panic!("picker stays open after toggling a project");
            };
            let field = list.field.clone().unwrap();
            field.update(cx, |field, cx| {
                field.set_value("project-099".to_owned(), window, cx);
            });
        });
        draws(2, window, cx).await;

        its.does(cx, |shell, window, cx| {
            let titles: Vec<String> = shell.lines(cx).into_iter().map(|l| l.title).collect();
            assert_eq!(titles, vec!["project-099"]);
            shell.take_choice(window, cx);
            shell.dismiss(window, cx);
        });
        draws(3, window, cx).await;

        its.does(cx, |_, window, cx| {
            let linked = form.read(cx).linked_projects().clone();
            assert_eq!(linked, [project_42, project_99].into());
            form.update(cx, |form, cx| {
                form.unlink_project(project_42, window, cx);
                form.unlink_project(project_42, window, cx);
            });
        });
        draws(2, window, cx).await;

        its.does(cx, |_, _, cx| {
            let linked = form.read(cx).linked_projects().clone();
            assert_eq!(linked, [project_99].into());
        });
    });
}
