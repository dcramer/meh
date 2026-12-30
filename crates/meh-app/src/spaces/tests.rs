use super::{
    can_promote_to_space, promote_draft, promote_note, promoted_new_space, promoted_space_name,
};
use crate::{
    linux::mock_shell::{draws, runs_in_a_window, until},
    overlays::Overlay,
    setup::Step,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
    drafts::Of,
    spaces,
    tabs::{Key, SpacePanel, Tab},
};
use meh_client_mock::Scenario;
use meh_link::{
    api::{
        Index, Listed, SpaceSummary, WorkerInfo, family, spaces::valid_name, threads::ArchiveThread,
    },
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{ChatRoom, Device, Project},
};
use meh_proto::{
    event::Archived,
    id::{ChatId, DeviceId, ProfileId, ProjectId, SpaceId, ThreadId},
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
                .field_for_test()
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

#[test]
fn overview_follows_space_documents_and_opens_settings_from_menu_path() {
    let name = "spaces::tests::overview_follows_space_documents_and_opens_settings_from_menu_path";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let (home_space, home_thread) = its.opens("Home", cx).await;
        its.does(cx, |shell, window, cx| shell.show_side(window, cx));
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
        let open_key = |shell: &Shell| {
            shell
                .side
                .tabs
                .split_at
                .clone()
                .or_else(|| shell.side.tabs.main_at.clone())
        };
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
            assert!(shell.side.space_files.all().next().is_none());
            assert!(shell.side.space_brief_preview.is_none());
            assert!(shell.side.space_memory_preview.is_none());
        });
    });
}

#[test]
fn space_overview_follows_files_opens_entries_and_navigates_linked_projects() {
    let name =
        "spaces::tests::space_overview_follows_files_opens_entries_and_navigates_linked_projects";
    runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
        let its = Its { shell, window };
        let (launch_space, launch_thread) = its.opens("Launch", cx).await;
        its.does(cx, |shell, window, cx| shell.show_side(window, cx));
        its.waits("space files preview on overview", cx, |shell, _| {
            shell
                .side
                .space_files
                .all()
                .next()
                .and_then(|live| live.now().here().cloned())
                .is_some()
        })
        .await;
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
            let key = shell
                .side
                .tabs
                .split_at
                .clone()
                .or_else(|| shell.side.tabs.main_at.clone());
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
            assert!(shell.side.space_files.all().next().is_none());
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
            shell.show_side(window, cx);
        });
        draws(2, window, cx).await;
        its.does(cx, |shell, _, _| {
            assert!(shell.side.space_brief.all().next().is_none());
            assert!(shell.side.space_memory.all().next().is_none());
            assert!(shell.side.space_files.all().next().is_none());
        });
    });
}

fn add_device(index: &mut Index, id: DeviceId, name: &str, group: Option<&str>, online: bool) {
    let key = DeviceKey::generate().public();
    let mut device = Device::new(name.into(), DeviceKind::Computer, key);
    device.group = group.map(str::to_owned);
    index.state.devices.insert(id, device);
    let mut worker = WorkerInfo {
        online,
        ..WorkerInfo::default()
    };
    worker.spaces.is_supported = true;
    index.workers.insert(id, worker);
}

fn add_project(index: &mut Index, id: ProjectId, name: &str, group: Option<&str>) {
    index.state.projects.insert(
        id,
        Project {
            name: name.into(),
            group: group.map(str::to_owned),
            ..Project::default()
        },
    );
}

fn add_chat(index: &mut Index, id: ChatId, group: Option<&str>) {
    index.state.chats.insert(
        id,
        ChatRoom {
            group: group.map(str::to_owned),
            ..ChatRoom::default()
        },
    );
}

fn summary_named(title: &str) -> Summary {
    meh_testing::thread_summary(title, ProfileId::made_at(1), 1)
}

fn add_thread(
    index: &mut Index,
    id: ThreadId,
    worker: DeviceId,
    target: ThreadTarget,
    title: &str,
    edit: impl FnOnce(&mut Summary),
) {
    let mut summary = summary_named(title);
    edit(&mut summary);
    index
        .threads
        .insert(id, Listed::new(worker, target, summary));
}

#[test]
fn promote_to_space_eligibility_name_and_draft() {
    let mut index = Index::default();
    let worker = DeviceId::made_at(1);
    let project = ProjectId::made_at(2);
    let chat = ChatId::made_at(3);
    let space = SpaceId::made_at(4);
    add_device(&mut index, worker, "atlas", None, true);
    add_project(&mut index, project, "web", None);
    add_chat(&mut index, chat, None);

    let project_thread = ThreadId::made_at(10);
    let chat_thread = ThreadId::made_at(11);
    let child_thread = ThreadId::made_at(12);
    let archived_thread = ThreadId::made_at(13);
    let expired_thread = ThreadId::made_at(14);
    let space_thread = ThreadId::made_at(15);

    add_thread(
        &mut index,
        project_thread,
        worker,
        project.into(),
        "Fix auth redirect",
        |_| {},
    );
    add_thread(
        &mut index,
        chat_thread,
        worker,
        chat.into(),
        "Brainstorm Q3 roadmap",
        |_| {},
    );
    add_thread(
        &mut index,
        child_thread,
        worker,
        project.into(),
        "Subthread",
        |s| s.parent = Some(project_thread),
    );
    add_thread(
        &mut index,
        archived_thread,
        worker,
        project.into(),
        "Old thread",
        |s| s.archived = Some(Archived::ByHand),
    );
    add_thread(
        &mut index,
        expired_thread,
        worker,
        project.into(),
        "Expired thread",
        |s| s.expired_at_ms = Some(1),
    );
    add_thread(
        &mut index,
        space_thread,
        worker,
        space.into(),
        "Home",
        |_| {},
    );

    assert!(can_promote_to_space(&index, project_thread));
    assert!(can_promote_to_space(&index, chat_thread));
    assert!(!can_promote_to_space(&index, child_thread));
    assert!(!can_promote_to_space(&index, archived_thread));
    assert!(!can_promote_to_space(&index, expired_thread));
    assert!(!can_promote_to_space(&index, space_thread));
    assert!(!can_promote_to_space(&index, ThreadId::made_at(999)));

    index.workers.get_mut(&worker).unwrap().spaces.is_supported = false;
    assert!(!can_promote_to_space(&index, project_thread));

    assert_eq!(promoted_space_name("  Fix\nlogin   bug  "), "Fix login bug");
    assert_eq!(promoted_space_name("   \n\t "), "");
    let long = format!("{} trailing words", "a".repeat(85));
    let clamped = promoted_space_name(&long);
    assert_eq!(clamped.chars().count(), 80);
    assert!(valid_name(&clamped).is_ok());

    let draft = promote_draft(project_thread, "Fix\nauth redirect", true);
    assert_eq!(
        draft,
        format!(
            "Adopt meh://thread/{project_thread} (\"Fix auth redirect\") into this Space with thread_adopt, read it with thread_read, set a concise Space brief with space_update, and capture the key context, decisions, and open work in MEMORY.md."
        )
    );
    let untitled_adopt = promote_draft(project_thread, "   ", true);
    assert!(untitled_adopt.starts_with(&format!(
        "Adopt meh://thread/{project_thread} into this Space with thread_adopt"
    )));
    assert!(untitled_adopt.contains("space_update"));
    let read_only = promote_draft(project_thread, "Deep tree", false);
    assert_eq!(
        read_only,
        format!(
            "Read meh://thread/{project_thread} (\"Deep tree\") with thread_read (its subthreads are too deep to adopt directly), set a concise Space brief with space_update, capture the key context, decisions, and open work in MEMORY.md, and confirm once everything is captured so I can archive the old thread."
        )
    );
    assert!(!read_only.contains("thread_adopt"));
    assert!(!read_only.contains("thread_update"));
    let untitled_read_only = promote_draft(project_thread, "   ", false);
    assert!(untitled_read_only.starts_with(&format!(
        "Read meh://thread/{project_thread} with thread_read (its subthreads are too deep to adopt directly)"
    )));
    assert!(untitled_read_only.contains("space_update"));
    assert!(!untitled_read_only.contains("thread_update"));
    let adopt_note = promote_note("Fix auth redirect", true, true);
    assert!(adopt_note.contains("adopt “Fix auth redirect”"));
    assert!(adopt_note.contains("set up the brief and memory"));
    let deep_note = promote_note("Fix auth redirect", true, false);
    assert!(deep_note.contains("set up the brief and memory"));
    assert!(deep_note.contains("too deep to adopt directly"));
    assert!(promote_note("Fix auth redirect", false, true).contains("different group"));
}

#[test]
fn promoted_new_space_prefills_title_group_device_and_links() {
    let mut index = Index::default();

    let atlas = DeviceId::made_at(1);
    let work_box = DeviceId::made_at(2);
    let personal_box = DeviceId::made_at(3);
    add_device(&mut index, atlas, "atlas", None, true);
    add_device(&mut index, work_box, "work-box", Some("Work"), true);
    add_device(
        &mut index,
        personal_box,
        "personal-box",
        Some("Personal"),
        true,
    );

    let work_project = ProjectId::made_at(10);
    let ungrouped_project = ProjectId::made_at(11);
    let work_chat = ChatId::made_at(12);
    add_project(&mut index, work_project, "payments", Some("Work"));
    add_project(&mut index, ungrouped_project, "notes", None);
    add_chat(&mut index, work_chat, Some("Work"));

    let work_thread = ThreadId::made_at(20);
    let chat_thread = ThreadId::made_at(21);
    let ungrouped_thread = ThreadId::made_at(22);
    add_thread(
        &mut index,
        work_thread,
        atlas,
        work_project.into(),
        "Migrate billing webhooks",
        |_| {},
    );
    add_thread(
        &mut index,
        chat_thread,
        atlas,
        work_chat.into(),
        "Q4 planning chat",
        |_| {},
    );
    add_thread(
        &mut index,
        ungrouped_thread,
        atlas,
        ungrouped_project.into(),
        "Home notes",
        |_| {},
    );

    let (new, promoting) = promoted_new_space(&index, work_thread, 100).unwrap();
    assert_eq!(new.name, "Migrate billing webhooks");
    assert_eq!(new.device, Some(work_box));
    assert_eq!(new.group.as_deref(), Some("Work"));
    assert_eq!(new.linked_projects, [work_project].into());
    assert_eq!(promoting.thread, work_thread);
    assert!(new.asks(&index).is_ok());

    let (new, _) = promoted_new_space(&index, chat_thread, 101).unwrap();
    assert_eq!(new.name, "Q4 planning chat");
    assert_eq!(new.device, Some(work_box));
    assert_eq!(new.group.as_deref(), Some("Work"));
    assert!(new.linked_projects.is_empty());
    assert!(new.asks(&index).is_ok());

    let (new, _) = promoted_new_space(&index, ungrouped_thread, 102).unwrap();
    assert_eq!(new.device, Some(atlas));
    assert_eq!(new.group, None);
    assert_eq!(new.linked_projects, [ungrouped_project].into());

    index.workers.get_mut(&work_box).unwrap().online = false;
    let (new, _) = promoted_new_space(&index, work_thread, 103).unwrap();
    assert_eq!(new.device, Some(atlas));
    assert_eq!(new.group.as_deref(), Some("Work"));
    assert_eq!(new.linked_projects, [work_project].into());
    assert!(new.asks(&index).is_ok());

    index.workers.get_mut(&atlas).unwrap().online = false;
    let (new, promoting) = promoted_new_space(&index, work_thread, 104).unwrap();
    assert_eq!(new.device, Some(personal_box));
    assert_eq!(new.group.as_deref(), Some("Personal"));
    assert_eq!(promoting.group.as_deref(), Some("Work"));
    assert!(new.linked_projects.is_empty());
    assert!(new.asks(&index).is_ok());

    let child = ThreadId::made_at(30);
    let grandchild = ThreadId::made_at(31);
    add_thread(
        &mut index,
        child,
        atlas,
        work_project.into(),
        "Child",
        |s| {
            s.parent = Some(work_thread);
        },
    );
    assert!(
        promoted_new_space(&index, work_thread, 105)
            .unwrap()
            .1
            .can_adopt
    );
    add_thread(
        &mut index,
        grandchild,
        atlas,
        work_project.into(),
        "Grandchild",
        |s| s.parent = Some(child),
    );
    assert!(
        !promoted_new_space(&index, work_thread, 106)
            .unwrap()
            .1
            .can_adopt
    );
    index.threads.get_mut(&grandchild).unwrap().summary.archived = Some(Archived::ByHand);
    assert!(
        !promoted_new_space(&index, work_thread, 107)
            .unwrap()
            .1
            .can_adopt,
        "archived grandchildren still count toward MOST_LEVELS_BELOW in gateway may_adopt"
    );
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
            assert_eq!(
                creating.form.read(cx).shows_icon_and_brief(),
                (true, true),
                "normal New space keeps icon picker and brief"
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
            assert_eq!(
                form.shows_icon_and_brief(),
                (false, false),
                "Promote mode hides icon picker and brief"
            );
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
            assert!(shell.space_to_start(cx).is_some(), "space is still unbegun");
            let of = Of::Thread(summary.thread_id);
            assert_eq!(shell.hub.read(cx).drafts().text(&of), expected_draft);
            assert_eq!(shell.composer.value(cx).as_str(), expected_draft);
            assert!(shell.composer.is_focused(window, cx));

            let edited = format!("{expected_draft} Focus on edge cases.");
            shell
                .composer
                .field_for_test()
                .update(cx, |field, cx| field.set_value(edited.clone(), window, cx));
            shell.composer_changed(cx);
            assert_eq!(shell.hub.read(cx).drafts().text(&of), edited);
            assert!(shell.space_to_start(cx).is_some());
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
            assert_eq!(
                creating.form.read(cx).shows_icon_and_brief(),
                (false, false)
            );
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
