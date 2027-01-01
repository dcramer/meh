use super::*;
use crate::{
    base::log,
    components::{
        spaces::tests::{keep_space, owned_by},
        threads,
    },
    workflows::settings_areas,
};
use meh_link::{
    api::automations::ListedAutomation,
    shared::vocabulary::{LONGEST, MOST_HEARD_AS, MOST_WORDS},
};
use meh_proto::{
    event::Archived,
    id::{AutomationId, AutomationRunId, SpaceId},
    thread::ThreadTarget,
};

fn read_settings(
    office: &Office,
    thread: ThreadId,
    about: &str,
) -> std::result::Result<Value, String> {
    let raw = office
        .gateway
        .with(|core| settings_areas::read(&core.view(), thread, about))
        .map_err(|error| error.to_string())?;
    Ok(serde_json::from_str(&raw).unwrap())
}

#[tokio::test]
async fn speech_words_can_be_read_and_updated_without_asking() {
    let office = Office::new();
    for alias in [
        "words",
        "speech",
        "custom vocabulary",
        "dictation",
        "word overrides",
    ] {
        let said = read_settings(&office, office.thread, alias).unwrap();
        assert_eq!(said["words"], json!([]), "{alias}");
        assert_eq!(said["limits"]["max_words"], json!(MOST_WORDS));
        assert_eq!(said["limits"]["max_heard_as"], json!(MOST_HEARD_AS));
        assert_eq!(said["limits"]["max_chars"], json!(LONGEST));
        assert_eq!(said["changes"][0]["change"], json!("words_set"));
    }

    let add = json!({
        "add": [
            {"word": "  Cramer  ", "heard_as": ["Kramer", "Kraner"]},
            {"word": "Supabase", "heard_as": ["super base"]},
        ],
    });
    let answer = office
        .asks_for("words_set", office.thread, "call-1", add.clone())
        .await
        .unwrap();
    assert_eq!(answer.permission, None, "no approval card");
    assert_eq!(answer.outcome, None);
    assert!(
        answer
            .for_the_agent
            .contains("added 2 words, added 3 overrides (2/200 words)"),
        "{answer:?}"
    );
    assert!(office.gateway.index().permissions.is_empty());

    let words = &office.gateway.index().state.words;
    assert_eq!(
        words["Cramer"].heard_as,
        ["Kramer".into(), "Kraner".into()].into()
    );
    assert_eq!(words["Supabase"].heard_as, ["super base".into()].into());

    let logged = office
        .gateway
        .with(|core| core.view().read(|db| log::read(db, 20, None)))
        .unwrap();
    assert!(
        logged
            .items
            .iter()
            .any(|line| line.what.contains("added Cramer to the names and words")),
        "{logged:?}"
    );
    assert!(
        logged
            .items
            .iter()
            .any(|line| line.what.contains("write Cramer instead of Kramer")),
        "{logged:?}"
    );

    let replay = office
        .asks_for("words_set", office.thread, "call-2", add)
        .await
        .unwrap();
    assert!(
        replay
            .for_the_agent
            .contains("already set that way (2/200 words)"),
        "{replay:?}"
    );

    let listed = read_settings(&office, office.thread, "words").unwrap();
    assert_eq!(
        listed["words"],
        json!([
            {"word": "Cramer", "heard_as": ["Kramer", "Kraner"]},
            {"word": "Supabase", "heard_as": ["super base"]},
        ])
    );

    let move_and_remove = json!({
        "remove_heard_as": [{"word": "cramer", "heard_as": ["kraner"]}],
        "remove_words": ["supabase"],
        "add": [{"word": "Sentry", "heard_as": ["Kraner", "century"]}],
    });
    let moved = office
        .asks_for("words_set", office.thread, "call-3", move_and_remove)
        .await
        .unwrap();
    assert!(
        moved
            .for_the_agent
            .contains("added 1 word, added 2 overrides, removed 1 word, removed 1 override"),
        "{moved:?}"
    );
    let words = &office.gateway.index().state.words;
    assert!(!words.contains_key("Supabase"));
    assert_eq!(words["Cramer"].heard_as, ["Kramer".into()].into());
    assert_eq!(
        words["Sentry"].heard_as,
        ["Kraner".into(), "century".into()].into()
    );

    let log_before = office
        .gateway
        .with(|core| core.view().read(|db| log::read(db, 100, None)))
        .unwrap()
        .items
        .len();
    let noop_replace = office
        .asks_for(
            "words_set",
            office.thread,
            "call-4",
            json!({
                "remove_words": ["Cramer"],
                "add": [{"word": "Cramer", "heard_as": ["Kramer"]}],
            }),
        )
        .await
        .unwrap();
    assert!(
        noop_replace
            .for_the_agent
            .contains("already set that way (2/200 words)"),
        "{noop_replace:?}"
    );
    let log_after = office
        .gateway
        .with(|core| core.view().read(|db| log::read(db, 100, None)))
        .unwrap()
        .items
        .len();
    assert_eq!(log_before, log_after);
}

#[tokio::test]
async fn speech_words_validation_errors_roll_back_the_whole_batch() {
    let office = Office::new();
    office
        .asks_for(
            "words_set",
            office.thread,
            "seed",
            json!({"add": [{"word": "Cramer", "heard_as": ["Kramer"]}]}),
        )
        .await
        .unwrap();

    let too_many_heard: Vec<String> = (0..201).map(|i| format!("w{i}")).collect();
    for bad in [
        json!({}),
        json!({"remove_heard_as": [{"word": "Cramer", "heard_as": []}]}),
        json!({"unknown": []}),
        json!({"add": [{"word": "Vercel", "heard_as": too_many_heard}]}),
        json!({
            "add": [
                {"word": "Vercel"},
                {"word": "Bad", "heard_as": ["Bad"]},
            ]
        }),
        json!({
            "add": [
                {"word": "Vercel"},
                {"word": "Other", "heard_as": ["kramer"]},
            ]
        }),
        json!({
            "add": [
                {"word": "Vercel"},
                {"word": "a".repeat(LONGEST + 1)},
            ]
        }),
        json!({
            "add": [
                {"word": "Vercel"},
                {"word": " ,. "},
            ]
        }),
    ] {
        let err = office
            .asks_for("words_set", office.thread, "bad", bad.clone())
            .await
            .unwrap_err();
        assert!(!err.is_empty(), "{bad}");
        let words = &office.gateway.index().state.words;
        assert!(
            !words.contains_key("Vercel"),
            "batch should have rolled back for {bad}: {words:?}"
        );
    }
}

#[tokio::test]
async fn speech_words_work_in_spaces_and_subthreads_but_not_archived_or_unattended() {
    let office = Office::new();

    let space_id = SpaceId::made_at(1);
    let mut space = owned_by(office.worker.id);
    let space_thread = ThreadId::made_at(10);
    space.thread_id = space_thread;
    keep_space(&office.gateway, space_id, &space);
    let space_target = ThreadTarget::Space(space_id);
    office.worker.reports(
        &office.gateway,
        Report::Thread {
            thread: space_thread,
            target: space_target,
            summary: Box::new(its()),
        },
    );
    let overview = read_settings(&office, space_thread, "unknown").unwrap();
    let areas = overview["areas"].as_array().unwrap().iter();
    let changes = areas.map(|its| {
        (
            its["about"].as_str(),
            its["changes"].as_array().map(Vec::len),
            its["note"].is_string(),
        )
    });
    assert_eq!(
        changes.collect::<Vec<_>>(),
        [
            (Some("extensions"), Some(0), true),
            (Some("connectors"), Some(0), true),
            (Some("skills"), Some(0), true),
            (Some("words"), Some(1), false),
        ]
    );
    assert!(read_settings(&office, space_thread, "words").is_ok());
    office
        .asks_for(
            "words_set",
            space_thread,
            "space-1",
            json!({"add": [{"word": "Linear"}]}),
        )
        .await
        .unwrap();
    assert!(office.gateway.index().state.words.contains_key("Linear"));

    space.deleting = true;
    keep_space(&office.gateway, space_id, &space);
    let err = read_settings(&office, space_thread, "words").unwrap_err();
    assert!(err.contains("being deleted"), "{err}");
    let err = office
        .asks_for(
            "words_set",
            space_thread,
            "space-deleting",
            json!({"add": [{"word": "Nope"}]}),
        )
        .await
        .unwrap_err();
    assert!(err.contains("being deleted"), "{err}");

    let subthread = ThreadId::made_at(11);
    let mut sub = its();
    sub.parent = Some(office.thread);
    office.lists(subthread, sub);
    office
        .asks_for(
            "words_set",
            subthread,
            "sub-1",
            json!({"add": [{"word": "Vercel"}]}),
        )
        .await
        .unwrap();
    assert!(office.gateway.index().state.words.contains_key("Vercel"));

    let archived_thread = ThreadId::made_at(12);
    let mut archived = its();
    archived.archived = Some(Archived::ByHand);
    office.lists(archived_thread, archived);
    assert!(
        office
            .asks_for(
                "words_set",
                archived_thread,
                "arch-1",
                json!({"add": [{"word": "Nope"}]}),
            )
            .await
            .is_err()
    );
    let archived_unknown = office
        .asks_for("future_change", archived_thread, "arch-2", json!({}))
        .await
        .unwrap_err();
    assert!(archived_unknown.contains("archived"), "{archived_unknown}");

    let auto_thread = ThreadId::made_at(13);
    office.lists(auto_thread, its());
    office
        .gateway
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                threads::set_automation(
                    step,
                    auto_thread,
                    ListedAutomation {
                        id: AutomationId::made_at(1),
                        run: AutomationRunId::made_at(1),
                        owner: office.project.into(),
                        promoted: false,
                    },
                )
            })
        })
        .unwrap();
    assert!(
        office
            .asks_for(
                "words_set",
                auto_thread,
                "auto-1",
                json!({"add": [{"word": "Nope"}]}),
            )
            .await
            .is_err()
    );

    let sandboxed_thread = ThreadId::made_at(14);
    let mut sandboxed = its();
    sandboxed.is_sandboxed = true;
    office.lists(sandboxed_thread, sandboxed);
    let overview = read_settings(&office, sandboxed_thread, "unknown").unwrap();
    assert!(
        overview["areas"]
            .as_array()
            .unwrap()
            .iter()
            .all(|area| area["about"] != json!("words"))
    );
    assert!(read_settings(&office, sandboxed_thread, "words").is_err());
    assert!(
        office
            .asks_for(
                "words_set",
                sandboxed_thread,
                "sb-1",
                json!({"add": [{"word": "Nope"}]}),
            )
            .await
            .is_err()
    );

    office
        .gateway
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    state.devices.get_mut(&office.worker.id).unwrap().group =
                        Some("work".to_owned());
                    Ok(())
                })
            })
        })
        .unwrap();
    let overview = read_settings(&office, office.thread, "unknown").unwrap();
    assert!(
        overview["areas"]
            .as_array()
            .unwrap()
            .iter()
            .all(|area| area["about"] != json!("words"))
    );
    assert!(read_settings(&office, office.thread, "words").is_err());
    assert!(
        office
            .asks_for(
                "words_set",
                office.thread,
                "grp-1",
                json!({"add": [{"word": "Nope"}]}),
            )
            .await
            .is_err()
    );
    assert!(!office.gateway.index().state.words.contains_key("Nope"));
}
