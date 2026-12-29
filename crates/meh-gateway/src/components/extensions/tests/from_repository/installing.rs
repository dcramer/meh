use super::super::super::{
    finding::{self, ExtensionWanted, Found},
    storage::refused,
    store,
    view_model::is_hidden,
};
use super::{
    super::super::{
        installing::{CheckedPackage, InstallExtension},
        repositories::{self, ToList, offers},
        requests::{approve_install, install_approved},
    },
    *,
};
use crate::shared::permissions::{
    Applied, Approval, AskedBy, GuardedAction, Leads, Look, Moot, Outcome, Prompt, approve_by_hand,
    keep_package,
};
use crate::{
    GatewayError,
    shared::{access::Moving, github::KnownRepository, repositories as shared_repositories},
};
use meh_daemon_common::git_credentials::CredentialSource;
use meh_link::{
    api::{extensions::AddFromRepository, members::RemoveDevice},
    shared::{ChatRoom, ProjectScope, SignInUse, Skills},
};
use meh_proto::{
    id::{ChatId, PermissionId, ProjectId},
    thread::ThreadTarget,
};
use std::{collections::BTreeMap, sync::Arc};

const ISNT_LISTED: &str = "isn't listed";

impl Home {
    fn wants(&self, name: &str) -> InstallExtension {
        let core = &mut *self.gateway().core();
        let view = core.view();
        let all = offers(view.mine(), &view.index().state);
        let its = all.into_iter().find(|its| its.id == own_id(name));
        let its = its.unwrap();
        InstallExtension {
            extension: its.id,
            package: its.mark,
            source: its.source.unwrap(),
            has_skills: false,
            asked_in: None,
        }
    }

    fn prompts(&self, action: &InstallExtension) -> std::result::Result<Prompt, Moot> {
        self.gateway()
            .with(|core| action.prompt(&core.view()))
            .unwrap()
    }

    fn approves(&self, by: &Caller, action: InstallExtension) -> Approval<InstallExtension> {
        self.gateway()
            .with(|core| approve_by_hand(&core.view(), by, action).unwrap())
    }

    async fn prepares(&self, approval: &Approval<InstallExtension>) -> Result<CheckedPackage> {
        InstallExtension::prepare(&Look::new(self.gateway().clone()), approval).await
    }

    fn applies(
        &self,
        approval: Approval<InstallExtension>,
        checked: CheckedPackage,
    ) -> Result<Outcome> {
        let applied = self
            .gateway()
            .with(|core| core.apply_approved(approval, checked))?;
        match applied {
            Applied::Done(outcome) => Ok(outcome),
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn it_asks_with_the_words_of_settings() {
    let home = Home::with(Folder::new().program("toy", "1")).await;
    let action = home.wants("toy");
    let prompt = home.prompts(&action).unwrap();
    assert_eq!(home.button("TOY").await.asks, Some(prompt.question));
    let from = &action.source.repository;
    assert_eq!(prompt.title, format!("Add TOY from {from}"));
    assert_eq!(prompt.done, format!("You added TOY from {from}"));
    let short = (&*prompt.doing, &*prompt.declined);
    assert_eq!(short, ("Adding TOY", "You didn't add TOY"));

    home.gateway().keeps(TOY, toy(&json!({}), "mine"));
    let prompt = home.prompts(&action).unwrap();
    assert_eq!(home.button("TOY").await.asks, Some(prompt.question));
    let short = (&*prompt.doing, &*prompt.declined);
    assert_eq!(short, ("Replacing TOY", "You didn't replace TOY"));

    home.adds("TOY").await;
    let have_it = Moot::Done(Outcome {
        says: "you have it already".to_owned(),
        renews_agent: true,
        awaits: None,
    });
    assert_eq!(home.prompts(&action), Err(have_it.clone()));

    home.pushes(Folder::new().program("toy", "2")).await;
    assert_eq!(home.prompts(&action), Err(have_it));
    let newer = home.wants("toy");
    let prompt = home.prompts(&newer).unwrap();
    let review = home.page(TOY).await.buttons.remove(0);
    assert_eq!(review.asks, Some(prompt.question));
    assert_eq!(prompt.doing, "Updating TOY");
    home.pushes(Folder::new().program("toy", "3")).await;
    assert!(matches!(home.prompts(&newer), Err(Moot::Gone(_))));
}

#[tokio::test]
async fn an_update_that_wants_nothing_more_has_a_question_too() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    let turns_off = Change::AutomaticUpdates { on: false };
    home.gateway().set(turns_off).unwrap();
    home.pushes(Folder::new().panel("toy", "2")).await;
    let question = home.prompts(&home.wants("toy")).unwrap().question;
    assert_eq!(question.title, "Update TOY?");
    assert!(question.text.contains("nothing new"), "{}", question.text);
}

#[tokio::test]
async fn a_replacement_that_wants_nothing_new_comes_with_its_question() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    let turns_off = Change::AutomaticUpdates { on: false };
    home.gateway().set(turns_off).unwrap();
    let wants_more = Folder::new().asking("toy", "2", &json!({"changes": true}));
    home.pushes(wants_more).await;
    let review = home.page(TOY).await.buttons.remove(0);
    assert_eq!(review.label, "Review");
    home.pushes(Folder::new().panel("toy", "3")).await;
    let update = home.page(TOY).await.buttons.remove(0);
    assert_eq!((&*update.label, update.asks), ("Update", None));
    let now = home.presses(&review).await.unwrap().unwrap().now;
    let asks = now.asks.as_ref().unwrap();
    assert!(asks.text.contains("nothing new"), "{}", asks.text);
    assert_eq!(home.presses(&now).await.unwrap(), None);
}

#[tokio::test]
async fn what_it_rests_on_changes_with_what_you_have_and_list() {
    let home = Home::with(Folder::new().panel("toy", "1").skill("ship")).await;
    let action = home.wants("toy");
    home.gateway()
        .set(Change::AddSkills {
            repository: ITS.to_owned(),
            group: None,
        })
        .unwrap();
    let basis = || home.prompts(&action).unwrap().basis;
    let first = basis();
    let removes = Change::RemoveSkills {
        repository: ITS.to_owned(),
    };
    home.gateway().set(removes).unwrap();
    assert_eq!(basis(), first, "it does the same without its skills");
    home.gateway()
        .set(Change::AddSkills {
            repository: ITS.to_owned(),
            group: None,
        })
        .unwrap();
    home.bench
        .edits(|state| state.extension_repositories.clear())
        .unwrap();
    assert_ne!(basis(), first, "it would list the repository");
    home.adds_the_repository();
    assert_eq!(basis(), first);
    home.gateway().keeps(TOY, toy(&json!({}), "mine"));
    assert_ne!(basis(), first);
}

#[tokio::test]
async fn an_extension_without_tools_that_is_there_already_starts_no_agent_anew() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let action = home.wants("toy");
    home.adds("TOY").await;
    let its = home.prompts(&action).unwrap_err();
    assert!(matches!(its, Moot::Done(its) if !its.renews_agent));
}

#[tokio::test]
async fn its_the_same_thing_whatever_case_the_repository_is_written_in() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let action = home.wants("toy");
    let mut lower = action.clone();
    lower.source.repository = lower.source.repository.to_lowercase();
    assert_ne!(action, lower);
    assert_eq!(action.subject(), lower.subject());

    let mut said = json!(action);
    let read = serde_json::from_value::<InstallExtension>(said.clone());
    assert_eq!(read.unwrap(), action);
    said["trusted"] = json!(true);
    serde_json::from_value::<InstallExtension>(said).unwrap_err();
}

#[tokio::test]
async fn it_installs_for_a_device_thats_removed_after_its_yes() {
    let home = Home::with(Folder::new().program("toy", "1").skill("ship")).await;
    home.gateway()
        .set(Change::AddSkills {
            repository: ITS.to_owned(),
            group: None,
        })
        .unwrap();
    home.bench
        .edits(|state| state.extension_repositories.clear())
        .unwrap();
    let laptop = Laptop::joins(home.gateway()).id;
    let caller = home.gateway().lets_in(laptop, &[Scope::Admin]).unwrap();
    let action = home.wants("toy");
    let (package, source) = (action.package.clone(), action.source.clone());
    let approval = home.approves(&caller, action);
    home.gateway().set(RemoveDevice { device: laptop }).unwrap();

    let checked = home.prepares(&approval).await.unwrap();
    assert!(home.kept(TOY).is_none(), "getting ready changes nothing");
    let outcome = home.applies(approval, checked).unwrap();
    assert_eq!((&*outcome.says, outcome.renews_agent), ("TOY is on", true));
    let kept = home.kept(TOY).unwrap();
    assert_eq!((kept.mark, kept.source), (package, Some(source)));
    let state = home.gateway().index().state;
    assert!(state.extension_repositories.contains_key(ITS));
    let last = home.gateway().audited(1).unwrap().remove(0);
    assert_eq!(last.what, "added the extension toy");
}

#[tokio::test]
async fn one_whose_database_cant_be_made_isnt_installed() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let mut package = toy(&json!({"database": true}), "1");
    package.migrations = vec![Migration {
        name: "001_init.sql".into(),
        sql: "CREATE TABL oops".into(),
    }];
    let mut action = home.wants("toy");
    action.package = package.mark();
    let gone = home.approves(&home.caller(), action.clone());
    let why = home.prepares(&gone).await.unwrap_err().to_string();
    assert!(why.contains("isn't in its repository"), "{why}");
    home.changes(|step| storage::put_files(step, &package));
    let approval = home.approves(&home.caller(), action);
    let why = home.prepares(&approval).await.unwrap_err().to_string();
    assert!(why.contains("syntax error"), "{why}");
    let other = home.approves(&home.caller(), home.wants("toy"));
    let checked = home.prepares(&other).await.unwrap();
    let why = home.applies(approval, checked).unwrap_err().to_string();
    assert!(why.contains("changed since"), "{why}");
    assert!(home.kept(TOY).is_none());
}

impl Home {
    async fn asked_and_approved(&self) -> (AddFromRepository, Approval<InstallExtension>) {
        let ExtensionAction::AddsFromRepository(asked) = self.button("TOY").await.does else {
            panic!("it's from a repository")
        };
        let approved = approve_install(self.gateway(), &self.caller(), &asked).unwrap();
        (asked, approved.continue_value().unwrap())
    }
}

#[tokio::test]
async fn a_push_right_after_the_click_asks_again_with_whats_there_now() {
    let home = Home::with(Folder::new().program("toy", "1")).await;
    let (asked, approval) = home.asked_and_approved().await;
    home.pushes(Folder::new().program("toy", "2")).await;
    let caller = home.caller();
    let installed = install_approved(home.gateway(), &caller, &asked, approval);
    let another = installed.await.unwrap().unwrap();
    assert!(home.kept(TOY).is_none());
    assert_eq!(home.presses(&another.now).await.unwrap(), None);
    assert!(home.kept(TOY).is_some());
}

#[tokio::test]
async fn settings_installs_for_a_device_thats_removed_right_after_its_click() {
    let home = Home::with(Folder::new().program("toy", "1")).await;
    let laptop = Laptop::joins(home.gateway()).id;
    let caller = home.gateway().lets_in(laptop, &[Scope::Admin]).unwrap();
    let asked = home.asked_and_approved().await.0;
    let approval = approve_install(home.gateway(), &caller, &asked).unwrap();
    let approval = approval.continue_value().unwrap();
    home.gateway().set(RemoveDevice { device: laptop }).unwrap();
    let installed = install_approved(home.gateway(), &caller, &asked, approval);
    assert_eq!(installed.await.unwrap(), None);
    assert!(home.kept(TOY).is_some());
}

#[tokio::test]
async fn nothing_approved_is_done_while_the_gateway_moves() {
    let home = Home::with(Folder::new().program("toy", "1")).await;
    let (asked, approval) = home.asked_and_approved().await;
    let caller = home.caller();
    let moves = |moving| home.gateway().core().moves(moving);
    moves(Moving::To("desk".into()));
    let installed = install_approved(home.gateway(), &caller, &asked, approval);
    assert!(matches!(installed.await, Err(GatewayError::Moving(_))));
    moves(Moving::No);
    assert!(home.kept(TOY).is_none());
}

#[tokio::test]
async fn a_name_is_said_as_it_was_shown() {
    let long = format!("Two\nlines {}", "x".repeat(200));
    let named = manifest("toy", &json!({})).replace("\"TOY\"", &json!(long).to_string());
    let home = Home::with(
        Folder::new()
            .panel("toy", "1")
            .file("extensions/toy/plugin.json", &named),
    )
    .await;
    let action = home.wants("toy");
    let title = home.prompts(&action).unwrap().title;
    let approval = home.approves(&home.caller(), action);
    let checked = home.prepares(&approval).await.unwrap();
    let says = home.applies(approval, checked).unwrap().says;
    assert_eq!(
        Some(says.strip_suffix(" is on").unwrap()),
        title
            .strip_prefix("Add ")
            .and_then(|its| its.strip_suffix(" from Acme/tools"))
    );
    assert!(!says.contains('\n') && says.len() < 200, "{says}");
}

#[tokio::test]
async fn one_thats_off_and_gone_from_its_repository_cant_be_asked_for() {
    let home = Home::with(Folder::new().program("toy", "1")).await;
    let old = home.wants("toy");
    home.adds("TOY").await;
    let turns_off = Change::TurnExtension {
        extension: TOY.to_owned(),
        on: false,
    };
    home.gateway().set(turns_off).unwrap();
    assert!(home.prompts(&old).is_ok());
    home.pushes(Folder::new().program("toy", "2")).await;
    assert!(matches!(home.prompts(&old), Err(Moot::Gone(_))));
    assert!(home.prompts(&home.wants("toy")).is_ok());
}

#[tokio::test]
async fn a_push_to_a_listed_repository_changes_nothing_about_what_was_shown() {
    let home = Home::with(Folder::new().program("toy", "1")).await;
    let action = home.wants("toy");
    home.changes(|step| {
        let package = store::package(step.tx(), &action.package)?.unwrap();
        Ok(keep_package(step.tx(), PermissionId::made_at(1), &package)?)
    });
    let shown = home.prompts(&action).unwrap();
    let more = json!({"say": true});
    home.pushes(Folder::new().asking("toy", "2", &more)).await;
    assert_ne!(home.wants("toy").package, action.package);
    assert_eq!(home.prompts(&action).unwrap(), shown);
    let approval = home.approves(&home.caller(), action.clone());
    let checked = home.prepares(&approval).await.unwrap();
    home.applies(approval, checked).unwrap();
    let state = home.gateway().index().state.clone();
    assert_eq!(state.extensions[&action.extension].mark, action.package);
}

#[tokio::test]
async fn an_installed_one_is_found_under_its_repositorys_new_name() {
    let home = Home::with(Folder::new().panel("toy", "1").panel("ball", "1")).await;
    home.adds("TOY").await;
    home.repository.is_renamed("Acme/better");
    home.commits(&Folder::new().panel("toy", "1").panel("ball", "2"));
    home.looks().await.unwrap();
    let by = AskedBy {
        thread: ThreadId::made_at(1),
        target: ProjectId::made_at(1).into(),
    };
    let listed = home
        .gateway()
        .with(|core| finding::listed_for_agents(&core.view(), by));
    let its = listed.iter().filter(|its| its["name"] == "toy");
    let its: Vec<_> = its.collect();
    assert_eq!(its.len(), 1, "{its:?}");
    assert_eq!(its[0]["from"], "Acme/better");
    let with = json!({"extension": "toy", "repository": "acme/better"});
    match home.agent_asks(by, with).unwrap() {
        Leads::IsDone(its) => assert!(its.says.contains("nothing to install"), "{its:?}"),
        _ => panic!("it's there already"),
    }
}

impl Home {
    fn asker(&self, group: Option<&str>) -> AskedBy {
        let project = ProjectId::made_at(1);
        let its = Project {
            group: group.map(str::to_owned),
            ..Project::default()
        };
        self.changes(|step| {
            step.edit(|state| {
                state.projects.insert(project, its);
                Ok(())
            })
        });
        AskedBy {
            thread: ThreadId::made_at(1),
            target: project.into(),
        }
    }

    fn agents_see(&self, by: AskedBy) -> Vec<String> {
        let core = &mut *self.gateway().core();
        let all = finding::listed_for_agents(&core.view(), by);
        let toys = all.iter().filter(|its| its["name"] == "toy");
        let toys = toys.map(|its| format!("{} {}", its["from"], its["state"]));
        toys.map(|its| its.replace('"', "")).collect()
    }

    fn agent_asks(&self, by: AskedBy, with: serde_json::Value) -> Result<Leads> {
        let wanted: ExtensionWanted = serde_json::from_value(with).unwrap();
        let core = &mut *self.gateway().core();
        match wanted.find(&core.view(), by)? {
            Found::Leads(leads) => Ok(leads),
            Found::IsntListed(repository) => Err(refused(&format!("{repository} {ISNT_LISTED}"))),
        }
    }
}

#[tokio::test]
async fn a_repository_for_another_groups_skills_is_unknown_to_an_agent() {
    let home = Home::new().await;
    let adds = Change::AddSkills {
        repository: ITS.to_owned(),
        group: Some("Work".to_owned()),
    };
    home.gateway().set(adds).unwrap();
    home.pushes(Folder::new().panel("toy", "1").skill("ship"))
        .await;
    home.gives_credentials();
    let with = || json!({"extension": "toy", "repository": ITS});
    let elsewhere = home.asker(Some("Home"));
    assert!(home.agents_see(elsewhere).is_empty());
    let why = home.agent_asks(elsewhere, json!({"extension": "toy"}));
    let why = why.err().unwrap().to_string();
    assert!(!why.contains("toy") && !why.contains("Acme/tools"), "{why}");
    let why = home.agent_asks(elsewhere, with()).err().unwrap();
    assert!(why.to_string().contains(ISNT_LISTED), "{why}");
    let there = home.asker(Some("Work"));
    assert_eq!(home.agents_see(there), ["Acme/tools offered"]);
    match home.agent_asks(there, with()).unwrap() {
        Leads::Asks(action) => assert_eq!(action.name(), "extension_install"),
        _ => panic!("it has to ask"),
    }
}

#[tokio::test]
async fn projects_and_chats_without_a_group_dont_know_whats_on_in_another() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let has_tools = running(toy(&json!({}), "mine"), "node");
    home.gateway().keeps(TOY, has_tools);
    let work = Some("Work");
    let all = [
        (None, false),
        (None, false),
        (None, true),
        (work, false),
        (work, false),
        (work, true),
        (Some("Home"), false),
    ];
    let ids: Vec<_> = all.iter().map(|_| ProjectId::made_at(1)).collect();
    let id = |at: usize| ids[at];
    let project = |at: usize| Project {
        group: all[at].0.map(str::to_owned),
        ..Project::default()
    };
    let target = |at: usize| match all[at].1 {
        true => ChatId::from_project(id(at)).into(),
        false => ThreadTarget::Project(id(at)),
    };
    home.changes(|step| {
        step.edit(|state| {
            for at in 0..all.len() {
                match target(at) {
                    ThreadTarget::Chat(chat) => {
                        let group = project(at).group;
                        let its = ChatRoom {
                            group,
                            ..ChatRoom::default()
                        };
                        state.chats.insert(chat, its);
                    }
                    _ => drop(state.projects.insert(id(at), project(at))),
                }
            }
            Ok(())
        })
    });
    let knows = |turn: &dyn Fn(&mut ProjectScope)| {
        let mut used_in = ProjectScope::default();
        used_in.turn_every(false);
        turn(&mut used_in);
        home.changes(|step| {
            step.edit(|state| {
                state.extensions_used_in.insert(TOY.to_owned(), used_in);
                Ok(())
            })
        });
        let state = &home.gateway().index().state;
        let known = (0..all.len()).filter(|at| !is_hidden(state, target(*at), "toy"));
        known.collect::<Vec<_>>()
    };
    let in_project = |at: usize| knows(&|its| its.turn_project(id(at), &project(at), true));
    assert_eq!(in_project(0), [0], "one without a group");
    assert_eq!(in_project(3), [3, 4, 5], "one of a group");
    assert_eq!(knows(&|its| its.turn_chats(true))[0], 2, "chats");
    assert_eq!(knows(&|its| its.turn_group("Work", true)), [3, 4, 5]);
    assert_eq!(knows(&|_| {}).len(), all.len(), "it's on nowhere");
}

#[tokio::test]
async fn a_listed_name_that_a_thread_cant_see_changes_nothing_it_hears() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let by = home.asker(Some("Home"));
    let mut action = home.wants("toy");
    home.changes(|step| {
        let package = store::package(step.tx(), &action.package)?.unwrap();
        Ok(keep_package(step.tx(), PermissionId::made_at(1), &package)?)
    });
    action.asked_in = by.target.project();
    let new = home.prompts(&action).unwrap();
    action.source.id = 999;
    assert!(matches!(home.prompts(&action), Err(Moot::Gone(_))));
    home.changes(|step| {
        step.edit(|state| {
            state.extension_repositories.clear();
            let skills = Skills {
                group: Some("Work".to_owned()),
                ..Skills::default()
            };
            state.skills.insert(ITS.to_owned(), skills);
            Ok(())
        })
    });
    let hidden = home.prompts(&action).unwrap();
    assert_eq!((&hidden.title, &hidden.doing), (&new.title, &new.doing));
    let detail = hidden.question.source.unwrap().detail;
    assert!(detail.contains("this may be another"), "{detail}");
    home.changes(|step| {
        step.change(|state: &mut State| state.catalogs.clear());
        Ok(())
    });
    let unread = home.prompts(&action).unwrap();
    let detail = unread.question.source.unwrap().detail;
    assert!(detail.contains("this may be another"), "{detail}");
    let approval = home.approves(&home.caller(), action.clone());
    let checked = home.prepares(&approval).await.unwrap();
    home.applies(approval, checked).unwrap();
    let state = home.gateway().index().state.clone();
    assert!(state.has_on(&action.extension));
    assert!(state.extension_repositories.is_empty());
}

#[tokio::test]
async fn a_hidden_one_newer_than_its_list_is_still_offered() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let source = home.wants("toy").source;
    let has_tools = running(toy(&json!({}), "newer"), "node");
    home.gateway().keeps(TOY, has_tools);
    let by = home.asker(None);
    home.changes(|step| {
        repositories::is_installed(step, (source.id, TOY), u64::MAX)?;
        step.edit(|state| {
            let kept = state.extensions.get_mut(TOY).unwrap();
            kept.source = Some(source.clone());
            let mut used_in = ProjectScope::default();
            used_in.turn_every(false);
            used_in.turn_group("Work", true);
            state.extensions_used_in.insert(TOY.to_owned(), used_in);
            Ok(())
        })
    });
    assert_eq!(home.agents_see(by), ["Acme/tools offered"]);
    let with = json!({"extension": "toy", "repository": ITS});
    match home.agent_asks(by, with).unwrap() {
        Leads::Asks(action) => assert_eq!(action.name(), "extension_install"),
        _ => panic!("it has to ask"),
    }
}

#[tokio::test]
async fn one_thats_on_stays_so_for_an_agent_when_its_newer_version_cant_be_used() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    let by = home.asker(None);
    home.pushes(Folder::new().file("extensions/toy/plugin.json", "{"))
        .await;
    assert_eq!(home.agents_see(by), ["Acme/tools on"]);
    match home.agent_asks(by, json!({"extension": "toy"})) {
        Ok(Leads::IsDone(its)) => assert!(its.says.contains("is on"), "{its:?}"),
        other => panic!("{:?}", other.map(|_| ())),
    }
}

#[tokio::test]
async fn an_agent_gets_the_one_with_that_name_before_one_with_that_title() {
    let mut folder = Folder::new().panel("toy", "1").panel("ball", "1");
    for (_, text) in &mut folder.0 {
        *text = text.replace("BALL", "toy");
    }
    let home = Home::with(folder).await;
    let asked = home.agent_asks(home.asker(None), json!({"extension": "toy"}));
    match asked.unwrap() {
        Leads::Asks(action) => assert_eq!(action.values()["extension"], TOY),
        _ => panic!("it has to ask"),
    }
}

#[tokio::test]
async fn an_unproven_repository_is_never_taken_for_the_listed_one() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let action = home.wants("toy");
    const LOCAL: u64 = 1 << 53;
    home.changes(|step| {
        step.change(|state: &mut State| {
            let catalog = state.catalogs.get_mut(ITS).unwrap();
            Arc::make_mut(catalog).id = LOCAL;
        });
        Ok(())
    });
    let named = |commit: &str| {
        let mut its = action.clone();
        its.source.commit = commit.to_owned();
        its
    };
    let another = home.prompts(&named("another"));
    assert!(matches!(another, Err(Moot::Gone(why)) if why.contains("another repository")));
    let same = home.prompts(&named(&action.source.commit)).unwrap();
    assert_eq!(same.question.title, "Add TOY?");
}

#[tokio::test]
async fn what_was_found_with_a_yes_replaces_an_older_list_of_the_same_repository() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let before = home.gateway().with(|core| {
        let view = core.view();
        view.mine::<State>().catalogs[ITS].clone()
    });
    let lists = |id: u64, commit: &str, refused: Option<&str>| {
        let known = KnownRepository {
            id,
            github_id: Some(id),
            name: before.name.clone(),
            commit: commit.to_owned(),
            ..KnownRepository::default()
        };
        let its = ToList {
            known,
            has_skills: false,
            entries: vec![],
            packages: BTreeMap::new(),
            refused: refused.map(str::to_owned),
        };
        let mut listed = false;
        home.changes(|step| {
            listed = repositories::list(step, ITS, (SignInUse::Never, None), its)?;
            Ok(())
        });
        home.gateway().with(|core| {
            let view = core.view();
            let its = &view.mine::<State>().catalogs[ITS];
            let refused = its.refused.as_ref().map(|its| its.commit.clone());
            (
                listed,
                its.id,
                its.commit.clone(),
                its.entries.len(),
                refused,
            )
        })
    };
    let (id, commit) = (before.id, before.commit.clone());
    assert_eq!(
        lists(999, "newer", None),
        (false, id, commit.clone(), 1, None)
    );
    let refused = lists(id, "broken", Some("it has over 100 extensions"));
    assert_eq!(refused, (true, id, commit, 1, Some("broken".to_owned())));
    assert_eq!(
        lists(id, "newer", None),
        (true, id, "newer".to_owned(), 0, None)
    );
}

#[tokio::test]
async fn a_list_mismatch_leaves_settings_kept_and_catalog_untouched() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let skills_only = KnownRepository {
        id: 42,
        github_id: Some(42),
        name: "acme/other".to_owned(),
        commit: "aaa".to_owned(),
        source: Some(CredentialSource::SignIn),
        unproven_commit: None,
    };
    let repo = "acme/other";
    home.changes(|step| {
        step.edit(|state| {
            state.skills.insert(
                repo.to_owned(),
                Skills {
                    sign_in: SignInUse::Never,
                    ..Skills::default()
                },
            );
            Ok(())
        })?;
        shared_repositories::keep(step, repo, &skills_only)
    });
    let incoming = ToList {
        known: KnownRepository {
            id: 99,
            github_id: Some(99),
            name: repo.to_owned(),
            commit: "bbb".to_owned(),
            source: Some(CredentialSource::SignIn),
            unproven_commit: None,
        },
        has_skills: false,
        entries: vec![],
        packages: BTreeMap::new(),
        refused: None,
    };
    let mut listed = true;
    home.changes(|step| {
        listed = repositories::list(step, repo, (SignInUse::ForThisName, None), incoming)?;
        Ok(())
    });
    assert!(!listed);
    home.gateway().with(|core| {
        let view = core.view();
        assert!(!view.index().state.extension_repositories.contains_key(repo));
        assert_eq!(view.index().state.sign_in_use(repo), SignInUse::Never);
        assert!(!view.mine::<State>().catalogs.contains_key(repo));
        assert_eq!(
            shared_repositories::known_as(&view, repo).unwrap(),
            Some(skills_only)
        );
    });
}

#[tokio::test]
async fn a_list_keeps_sticky_id_and_merges_kept_on_fresh_read() {
    const LOCAL: u64 = (1 << 52) | 11;
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let commit = home
        .gateway()
        .with(|core| core.view().mine::<State>().catalogs[ITS].commit.clone());
    home.changes(|step| {
        step.change(|state: &mut State| {
            let catalog = state.catalogs.get_mut(ITS).unwrap();
            Arc::make_mut(catalog).id = LOCAL;
        });
        shared_repositories::keep(
            step,
            ITS,
            &KnownRepository {
                id: LOCAL,
                github_id: None,
                name: "Acme/tools".to_owned(),
                commit: commit.clone(),
                source: Some(CredentialSource::CredentialHelper),
                unproven_commit: Some("stale".to_owned()),
            },
        )
    });
    let same_commit = ToList {
        known: KnownRepository {
            id: 42,
            github_id: Some(42),
            name: "Acme/tools".to_owned(),
            commit: commit.clone(),
            source: Some(CredentialSource::Anonymous),
            unproven_commit: None,
        },
        has_skills: false,
        entries: vec![],
        packages: BTreeMap::new(),
        refused: None,
    };
    let mut listed = false;
    home.changes(|step| {
        listed = repositories::list(step, ITS, (SignInUse::ForThisName, None), same_commit)?;
        Ok(())
    });
    assert!(listed);
    let after_same = home.gateway().with(|core| {
        shared_repositories::known_as(&core.view(), ITS)
            .unwrap()
            .unwrap()
    });
    assert_eq!(after_same.id, LOCAL);
    assert_eq!(after_same.github_id, Some(42));
    assert_eq!(after_same.commit, commit);
    assert_eq!(after_same.source, Some(CredentialSource::CredentialHelper));
    assert_eq!(after_same.unproven_commit, None);

    let newer = ToList {
        known: KnownRepository {
            id: 42,
            github_id: Some(42),
            name: "Acme/tools".to_owned(),
            commit: "newer".to_owned(),
            source: Some(CredentialSource::Anonymous),
            unproven_commit: None,
        },
        has_skills: false,
        entries: vec![],
        packages: BTreeMap::new(),
        refused: None,
    };
    let mut listed = false;
    home.changes(|step| {
        listed = repositories::list(step, ITS, (SignInUse::ForThisName, None), newer)?;
        Ok(())
    });
    assert!(listed);
    let after_newer = home.gateway().with(|core| {
        let view = core.view();
        (
            view.mine::<State>().catalogs[ITS].id,
            view.mine::<State>().catalogs[ITS].commit.clone(),
            shared_repositories::known_as(&view, ITS).unwrap().unwrap(),
        )
    });
    assert_eq!(after_newer.0, LOCAL);
    assert_eq!(after_newer.1, "newer");
    assert_eq!(after_newer.2.id, LOCAL);
    assert_eq!(after_newer.2.github_id, Some(42));
    assert_eq!(after_newer.2.commit, "newer");
    assert_eq!(
        after_newer.2.source,
        Some(CredentialSource::CredentialHelper)
    );

    let synthetic = ToList {
        known: KnownRepository {
            id: LOCAL,
            github_id: None,
            name: "Acme/tools".to_owned(),
            commit: "synthetic".to_owned(),
            source: None,
            unproven_commit: None,
        },
        has_skills: false,
        entries: vec![],
        packages: BTreeMap::new(),
        refused: None,
    };
    let mut listed = false;
    home.changes(|step| {
        listed = repositories::list(step, ITS, (SignInUse::Never, None), synthetic)?;
        Ok(())
    });
    assert!(listed);
    let after_synthetic = home.gateway().with(|core| {
        shared_repositories::known_as(&core.view(), ITS)
            .unwrap()
            .unwrap()
    });
    assert_eq!(after_synthetic.commit, "newer");
    assert_eq!(after_synthetic.github_id, Some(42));
    assert_eq!(
        after_synthetic.source,
        Some(CredentialSource::CredentialHelper)
    );
}

#[tokio::test]
async fn an_unparseable_stored_package_closes_as_missing_instead_of_erroring() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let mut action = home.wants("toy");
    action.package = "corrupted-mark".to_owned();
    home.changes(|step| {
        step.tx()
            .execute(
                "INSERT INTO permission_files (permission, kind, mark, content)
             VALUES (?1, 'extension', ?2, ?3)",
                rusqlite::params![
                    PermissionId::made_at(1).to_string(),
                    action.package.as_str(),
                    b"not valid json".as_slice()
                ],
            )
            .unwrap();
        Ok(())
    });
    let prompted = home
        .gateway()
        .with(|core| action.prompt(&core.view()))
        .unwrap();
    assert!(matches!(
        prompted,
        Err(Moot::Gone(why)) if why.contains("isn't in its repository any more")
    ));
}

#[tokio::test]
async fn an_api_outage_install_adopts_kept_github_id_when_catalog_is_not_yet_built() {
    const LOCAL: u64 = (1 << 52) | 17;
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let mut action = home.wants("toy");
    let package = home
        .gateway()
        .with(|core| core.view().read(|db| store::package(db, &action.package)))
        .unwrap()
        .unwrap();
    let github_id = action.source.id;
    let commit = action.source.commit.clone();
    action.source.id = LOCAL;
    home.changes(|step| {
        step.change(|state: &mut State| {
            state.catalogs.remove(ITS);
        });
        store::put_catalog(step.tx(), ITS, None)?;
        keep_package(step.tx(), PermissionId::made_at(1), &package)?;
        shared_repositories::keep(
            step,
            ITS,
            &KnownRepository {
                id: github_id,
                github_id: Some(github_id),
                name: action.source.repository.clone(),
                commit: commit.clone(),
                source: Some(CredentialSource::Anonymous),
                unproven_commit: None,
            },
        )
    });
    let mut mismatched = action.clone();
    mismatched.source.commit = "older-commit".to_owned();
    assert!(matches!(
        home.prompts(&mismatched),
        Err(Moot::Gone(why)) if why.contains("another repository")
    ));

    let caller = home.caller();
    let approval = home.approves(&caller, action);
    let checked = home.prepares(&approval).await.unwrap();
    home.applies(approval, checked).unwrap();
    let installed = home.gateway().index().state.extensions[&own_id("toy")]
        .source
        .clone()
        .unwrap();
    let catalog_id = home
        .gateway()
        .with(|core| core.view().mine::<State>().catalogs[ITS].id);
    assert_eq!(installed.id, github_id);
    assert_eq!(catalog_id, github_id);
}

#[tokio::test]
async fn an_install_refuses_when_extension_repositories_are_full() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let action = home.wants("toy");
    home.changes(|step| {
        step.edit(|state| {
            state.extension_repositories.remove(ITS);
            state.skills.insert(ITS.to_owned(), Skills::default());
            for i in 0..500 {
                state
                    .extension_repositories
                    .insert(format!("acme/repo-{i}"), Default::default());
            }
            Ok(())
        })
    });
    let caller = home.caller();
    let approval = home.approves(&caller, action);
    let checked = home.prepares(&approval).await.unwrap();
    let err = home.applies(approval, checked).unwrap_err();
    assert!(matches!(err, GatewayError::CantSet(_)), "{err:?}");
    assert!(!home.gateway().index().state.has_on(&own_id("toy")));
}
