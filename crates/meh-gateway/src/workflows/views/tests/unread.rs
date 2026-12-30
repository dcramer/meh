use super::*;
use crate::{
    base::work::{End, Next},
    components::views,
    now_ms,
    shared::api::Software,
    workflows::{
        devices::{app_closed, app_opened},
        index_stream::get_index,
        views::unread::{
            POLL_EVERY, on_page_opened, poll as poll_page, poll_now as poll_page_glance,
        },
    },
};
use meh_link::api::{
    Index,
    background_jobs::{JobKey, JobKind},
    devices::GetIndex,
};
use meh_proto::{
    extension::{API, ExtensionId, PageId},
    ui::{PageKey, PageUnread, Tone},
};

const ACCOUNT_GLANCE: &str = r#"import { extension, ui, type AccountPage } from "meh";
export default extension<AccountPage>({
  page: {
    async glance({ get }) {
      const data = await get<{ latest?: string; unread?: boolean; tone?: "good" | "warn" | "bad" }>("https://acme.dev/glance");
      return data;
    },
    render: () => ui.text("Account page body"),
  },
  pages: {
    alerts: {
      async glance({ get }) {
        const data = await get<{ latest?: string; unread?: boolean; tone?: "good" | "warn" | "bad" }>("https://acme.dev/alerts");
        return data;
      },
      render: () => ui.text("Alerts body"),
    },
  },
});"#;

fn glance_package() -> Package {
    acting(ACCOUNT_GLANCE, |its| {
        its["api"] = json!(API);
        its["page"] = json!({"name": "Home", "icon": "box", "of": "account"});
        its["pages"] = json!({
            "alerts": {"name": "Alerts", "icon": "bell", "of": "account"},
        });
    })
}

async fn look_account(acme: &Acme, page: Option<PageId>) -> Looked {
    let asked = LookAtPage {
        extension: acme.id.as_str().to_owned(),
        page,
        of: PageOf::Account,
        at: None,
        page_hash: None,
        supports_prompt: false,
        supports_destination: false,
        supports_copy: false,
        reload: false,
    };
    meh_testing::soon(look_at_page(acme.gateway.clone(), acme.caller(), asked))
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn page_glance_tracks_unread_clears_on_open_and_persists_seen_across_restart() {
    let (acme, bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.signs_in().await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "inv-1", "tone": "warn"}),
    );
    acme.says(
        "https://acme.dev/alerts",
        200,
        None,
        json!({"latest": "al-1", "tone": "bad"}),
    );

    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };
    let alerts_id: PageId = "alerts".parse().unwrap();
    let alerts_key = PageKey::Account {
        extension: acme.id,
        page: Some(alerts_id),
    };

    poll_page_glance(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();
    poll_page_glance(acme.gateway.clone(), alerts_key.to_string())
        .await
        .unwrap();

    assert_eq!(
        acme.gateway.index().pages_unread.get(&home_key),
        Some(&PageUnread {
            tone: Some(Tone::Warn)
        })
    );
    assert_eq!(
        acme.gateway.index().pages_unread.get(&alerts_key),
        Some(&PageUnread {
            tone: Some(Tone::Bad)
        })
    );

    let looked = look_account(&acme, None).await;
    assert!(matches!(looked.is, Saw::View(_)));
    assert_eq!(acme.gateway.index().pages_unread.get(&home_key), None);
    assert_eq!(
        acme.gateway.index().pages_unread.get(&alerts_key),
        Some(&PageUnread {
            tone: Some(Tone::Bad)
        })
    );

    let reopened = bench.opened_again_online();
    assert!(reopened.index().pages_unread.is_empty());

    poll_page_glance(reopened.clone(), home_key.to_string())
        .await
        .unwrap();
    assert_eq!(
        reopened.index().pages_unread.get(&home_key),
        None,
        "persisted seen_latest keeps dot off after restart when latest is unchanged"
    );

    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "inv-2", "tone": "bad"}),
    );
    poll_page_glance(reopened.clone(), home_key.to_string())
        .await
        .unwrap();
    assert_eq!(
        reopened.index().pages_unread.get(&home_key),
        Some(&PageUnread {
            tone: Some(Tone::Bad)
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn opening_page_before_first_poll_records_seen_cursor_and_clears_boolean_unread() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.signs_in().await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "v10"}),
    );
    acme.says(
        "https://acme.dev/alerts",
        200,
        None,
        json!({"unread": true, "tone": "warn"}),
    );

    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };
    let alerts_id: PageId = "alerts".parse().unwrap();
    let alerts_key = PageKey::Account {
        extension: acme.id,
        page: Some(alerts_id),
    };

    acme.gateway
        .with(|core| app_opened(core, acme.laptop.id, Software::default()));
    let looked = look_account(&acme, None).await;
    assert!(matches!(looked.is, Saw::View(_)));

    meh_testing::until(
        async || {
            acme.gateway
                .with(|core| views::seen_latest(&core.view(), home_key))
        },
        |seen| seen.as_deref() == Some("v10"),
    )
    .await;

    poll_page_glance(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();
    assert_eq!(acme.gateway.index().pages_unread.get(&home_key), None);

    poll_page_glance(acme.gateway.clone(), alerts_key.to_string())
        .await
        .unwrap();
    assert_eq!(
        acme.gateway.index().pages_unread.get(&alerts_key),
        Some(&PageUnread {
            tone: Some(Tone::Warn)
        })
    );
    let looked = look_account(&acme, Some(alerts_id)).await;
    assert!(matches!(looked.is, Saw::View(_)));
    assert_eq!(acme.gateway.index().pages_unread.get(&alerts_key), None);

    acme.asked();
    let stale_before_ms = crate::now_ms().saturating_sub(POLL_EVERY.as_millis() as u64);
    let plan = acme.gateway.with(|core| {
        let view = core.view();
        let identity = views::page_identity(&view, alerts_key).unwrap();
        views::plan_opened(
            &view,
            alerts_key,
            &identity,
            crate::now_ms(),
            stale_before_ms,
        )
        .unwrap()
    });
    assert!(
        !plan.needs_refresh,
        "reopening a fresh boolean-unread page should not schedule another glance"
    );
    let looked_again = look_account(&acme, Some(alerts_id)).await;
    assert!(matches!(looked_again.is, Saw::View(_)));
    assert!(acme.asked().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_and_switching_accounts_clears_unread_and_seen_cursor() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.has_user_id(Some("user-a"));
    acme.signs_in_as(Some("alice@acme.dev")).await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "same-cursor", "tone": "warn"}),
    );
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };
    poll_page_glance(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();
    assert!(acme.gateway.index().pages_unread.contains_key(&home_key));

    let looked = look_account(&acme, None).await;
    assert!(matches!(looked.is, Saw::View(_)));
    assert_eq!(
        acme.gateway
            .with(|core| views::seen_latest(&core.view(), home_key))
            .as_deref(),
        Some("same-cursor")
    );

    acme.has_user_id(Some("user-b"));
    acme.signs_in_as(Some("bob@acme.dev")).await;
    assert_eq!(
        acme.gateway
            .with(|core| views::seen_latest(&core.view(), home_key)),
        None,
        "switching accounts must clear previous account's seen cursor"
    );
    assert!(acme.gateway.index().pages_unread.is_empty());

    poll_page_glance(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();
    assert_eq!(
        acme.gateway.index().pages_unread.get(&home_key),
        Some(&PageUnread {
            tone: Some(Tone::Warn)
        })
    );
}

#[tokio::test(start_paused = true)]
async fn page_glance_polling_only_runs_while_an_app_is_connected() {
    let bench = Bench::new();
    let project_id = ProjectId::made_at(1);
    bench.gateway.set(project(project_id, "calc")).unwrap();
    let app = Laptop::joins(&bench.gateway);
    let manifest = json!({
        "name": "probe",
        "description": "Probe",
        "extensions": {
            "tools.meh": {
                "api": API,
                "name": "Probe",
                "page": {"name": "Probe", "icon": "box", "of": "project"},
            }
        }
    })
    .to_string();
    let code = r#"import { extension, ui } from "meh";
export default extension({
  page: {
    glance: () => ({ latest: "p-1", tone: "good" }),
    render: () => ui.text("probe"),
  },
});"#;
    let pkg = Package::new(manifest, code);
    bench.gateway.keeps("own:probe", pkg);

    let ext_id: ExtensionId = "own:probe".parse().unwrap();
    let key = PageKey::Project {
        project: project_id,
        extension: ext_id,
        page: None,
    };

    let working = tokio::spawn(bench.gateway.clone().works());
    tokio::time::sleep(POLL_EVERY * 2).await;
    assert!(
        bench.gateway.index().pages_unread.is_empty(),
        "polling must not run when no app is connected"
    );

    bench
        .gateway
        .with(|core| app_opened(core, app.id, Software::default()));
    let unread = meh_testing::until(
        async || bench.gateway.index().pages_unread.get(&key).copied(),
        Option::is_some,
    )
    .await;
    assert_eq!(
        unread,
        Some(PageUnread {
            tone: Some(Tone::Good)
        })
    );

    let looked = look_at_page(
        bench.gateway.clone(),
        bench.gateway.lets_in(app.id, &[Scope::Read]).unwrap(),
        LookAtPage {
            extension: ext_id.as_str().to_owned(),
            page: None,
            of: PageOf::Project {
                project: project_id,
            },
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_destination: false,
            supports_copy: false,
            reload: false,
        },
    )
    .await
    .unwrap();
    assert!(matches!(looked.is, Saw::View(_)));
    assert_eq!(bench.gateway.index().pages_unread.get(&key), None);

    bench.gateway.with(|core| app_closed(core, app.id));
    let manifest_v2 = json!({
        "name": "probe",
        "description": "Probe",
        "extensions": {
            "tools.meh": {
                "api": API,
                "name": "Probe",
                "page": {"name": "Probe", "icon": "box", "of": "project"},
            }
        }
    })
    .to_string();
    let code_v2 = r#"import { extension, ui } from "meh";
export default extension({
  page: {
    glance: () => ({ latest: "p-2", tone: "bad" }),
    render: () => ui.text("probe v2"),
  },
});"#;
    bench
        .gateway
        .keeps("own:probe", Package::new(manifest_v2, code_v2));
    tokio::time::sleep(POLL_EVERY * 2).await;
    assert_eq!(
        bench.gateway.index().pages_unread.get(&key),
        None,
        "polling must stop once all apps disconnect"
    );
    working.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn older_and_newer_clients_exchange_index_without_breaking() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.signs_in().await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "inv-9"}),
    );
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };
    poll_page_glance(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();

    let old_index = get_index(
        acme.gateway.clone(),
        acme.caller(),
        GetIndex {
            knows_chats: true,
            asks_for_views: true,
            asks_for_facts: false,
            knows_extensions: 18,
            knows_spaces: true,
            knows_artifacts: false,
            knows_global_artifacts: false,
            knows_automations: false,
            knows_client_scopes: false,
        },
    )
    .await
    .unwrap();
    assert!(old_index.pages_unread.is_empty());
    let old_json = serde_json::to_value(&old_index).unwrap();
    assert!(old_json.get("pages_unread").is_none());

    let new_index = get_index(
        acme.gateway.clone(),
        acme.caller(),
        GetIndex {
            knows_chats: true,
            asks_for_views: true,
            asks_for_facts: false,
            knows_extensions: API,
            knows_spaces: true,
            knows_artifacts: true,
            knows_global_artifacts: true,
            knows_automations: true,
            knows_client_scopes: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        new_index.pages_unread.get(&home_key),
        Some(&PageUnread { tone: None })
    );

    let from_older_gateway: Index = serde_json::from_value(old_json).unwrap();
    assert!(from_older_gateway.pages_unread.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_accounts_during_post_open_refresh_does_not_mark_new_account_seen() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.has_user_id(Some("user-a"));
    acme.signs_in_as(Some("alice@acme.dev")).await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "shared-cursor", "tone": "warn"}),
    );
    acme.gateway
        .with(|core| app_opened(core, acme.laptop.id, Software::default()));
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };

    acme.holds_its_answers();
    let looked = look_account(&acme, None).await;
    assert!(matches!(looked.is, Saw::View(_)));
    acme.is_asked_for("https://acme.dev/glance").await;

    acme.has_user_id(Some("user-b"));
    acme.answers_again();
    acme.signs_in_as(Some("bob@acme.dev")).await;

    meh_testing::until(
        async || {
            acme.gateway
                .with(|core| !views::has_pending_open_refresh(&core.view(), home_key))
        },
        |done| *done,
    )
    .await;

    assert_eq!(
        acme.gateway
            .with(|core| views::seen_latest(&core.view(), home_key)),
        None,
        "stale post-open refresh from user-a must not mark user-b's page seen"
    );

    poll_page_glance(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();
    assert_eq!(
        acme.gateway.index().pages_unread.get(&home_key),
        Some(&PageUnread {
            tone: Some(Tone::Warn)
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnecting_last_app_cancels_queued_and_in_flight_page_glance() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.signs_in().await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "inv-1"}),
    );
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };

    acme.gateway
        .with(|core| app_opened(core, acme.laptop.id, Software::default()));
    let hold1 = turns(&acme.gateway).for_a_look(acme.id.as_str()).await;
    let hold2 = turns(&acme.gateway).for_a_look(acme.id.as_str()).await;
    acme.asked();

    let queued = tokio::spawn(poll_page(acme.gateway.clone(), home_key.to_string()));
    meh_testing::until(
        async || {
            acme.gateway
                .with(|core| views::glances_cancel_receivers(&core.view()))
        },
        |count| *count > 0,
    )
    .await;
    acme.gateway.with(|core| app_closed(core, acme.laptop.id));
    let outcome = meh_testing::soon(queued).await.unwrap();
    assert_eq!(outcome, Ok(Next::Usual));
    assert!(
        acme.asked().is_empty(),
        "queued glance must cancel without calling external API when last app disconnects"
    );
    drop((hold1, hold2));

    acme.gateway
        .with(|core| app_opened(core, acme.laptop.id, Software::default()));
    acme.holds_its_answers();
    let in_flight = tokio::spawn(poll_page(acme.gateway.clone(), home_key.to_string()));
    acme.is_asked_for("https://acme.dev/glance").await;
    acme.gateway.with(|core| app_closed(core, acme.laptop.id));
    let outcome = meh_testing::soon(in_flight).await.unwrap();
    assert_eq!(outcome, Ok(Next::Usual));
    acme.answers_again();
    assert!(acme.gateway.index().pages_unread.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_poll_during_post_open_refresh_cannot_defeat_mark_as_read() {
    let (acme, bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.signs_in().await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "v1", "tone": "bad"}),
    );
    acme.gateway
        .with(|core| app_opened(core, acme.laptop.id, Software::default()));
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };

    acme.holds_its_answers();
    let looked = look_account(&acme, None).await;
    assert!(matches!(looked.is, Saw::View(_)));
    acme.is_asked_for("https://acme.dev/glance").await;

    let current_gen = acme
        .gateway
        .with(|core| views::page_generation(&core.view(), home_key));
    let applied = acme.gateway.with(|core| {
        views::record_glance(
            &mut core.view(),
            home_key,
            current_gen,
            Some(meh_proto::ui::PageGlance {
                latest: Some("v1".into()),
                unread: None,
                tone: Some(Tone::Bad),
            }),
            crate::now_ms(),
        )
    });
    assert!(
        !applied,
        "scheduled poll must not overwrite state while post-open refresh is pending"
    );
    let poll_result = poll_page(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();
    assert_eq!(poll_result, Next::Usual);

    acme.answers_again();
    meh_testing::until(
        async || {
            acme.gateway
                .with(|core| views::seen_latest(&core.view(), home_key))
        },
        |seen| seen.as_deref() == Some("v1"),
    )
    .await;
    assert_eq!(acme.gateway.index().pages_unread.get(&home_key), None);

    let reopened = bench.opened_again_online();
    poll_page_glance(reopened.clone(), home_key.to_string())
        .await
        .unwrap();
    assert_eq!(reopened.index().pages_unread.get(&home_key), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn updating_extension_to_drop_glance_clears_dots_across_all_projects() {
    let bench = Bench::new();
    let p1 = ProjectId::made_at(1);
    let p2 = ProjectId::made_at(2);
    bench.gateway.set(project(p1, "api")).unwrap();
    bench.gateway.set(project(p2, "web")).unwrap();
    let manifest = json!({
        "name": "multi",
        "description": "Multi",
        "extensions": {
            "tools.meh": {
                "api": API,
                "name": "Multi",
                "page": {"name": "Multi", "icon": "box", "of": "project"},
            }
        }
    })
    .to_string();
    let with_glance = r#"import { extension, ui } from "meh";
export default extension({
  page: {
    glance: () => ({ latest: "m-1", tone: "warn" }),
    render: () => ui.text("multi"),
  },
});"#;
    bench
        .gateway
        .keeps("own:multi", Package::new(manifest.clone(), with_glance));

    let ext: ExtensionId = "own:multi".parse().unwrap();
    let k1 = PageKey::Project {
        project: p1,
        extension: ext,
        page: None,
    };
    let k2 = PageKey::Project {
        project: p2,
        extension: ext,
        page: None,
    };
    poll_page_glance(bench.gateway.clone(), k1.to_string())
        .await
        .unwrap();
    poll_page_glance(bench.gateway.clone(), k2.to_string())
        .await
        .unwrap();
    assert!(bench.gateway.index().pages_unread.contains_key(&k1));
    assert!(bench.gateway.index().pages_unread.contains_key(&k2));

    let without_glance = r#"import { extension, ui } from "meh";
export default extension({
  page: {
    render: () => ui.text("multi without glance"),
  },
});"#;
    bench
        .gateway
        .keeps("own:multi", Package::new(manifest, without_glance));
    let next = poll_page_glance(bench.gateway.clone(), k1.to_string())
        .await
        .unwrap();
    assert_eq!(next, Next::Usual);
    assert!(
        bench.gateway.index().pages_unread.is_empty(),
        "dropping glance() must clear unread dots across all projects"
    );
    let begun = bench.gateway.with(|core| {
        core.view()
            .work(|work| work.begin(&bench.gateway, now_ms()))
    });
    assert!(
        begun.iter().all(|it| it.key.of != JobKind::PageGlances),
        "dropping glance() must unschedule PageGlances jobs across all projects"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn repeated_opens_after_failed_post_open_refresh_respect_backoff() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.signs_in().await;
    acme.says("https://acme.dev/glance", 500, None, json!({"err": "down"}));
    acme.gateway
        .with(|core| app_opened(core, acme.laptop.id, Software::default()));
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };

    let looked = look_account(&acme, None).await;
    assert!(matches!(looked.is, Saw::View(_)));
    let retry_at = meh_testing::until(
        async || {
            acme.gateway.with(|core| {
                let view = core.view();
                if views::has_pending_open_refresh(&view, home_key) {
                    return None;
                }
                views::backoff_until(&view, home_key, crate::now_ms())
            })
        },
        Option::is_some,
    )
    .await
    .unwrap();
    assert!(retry_at > crate::now_ms());

    acme.asked();
    let looked_again = look_account(&acme, None).await;
    assert!(matches!(looked_again.is, Saw::View(_)));
    let poll_next = poll_page(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();
    assert_eq!(poll_next, Next::At(retry_at));
    let asked = acme.asked();
    assert!(
        asked.is_empty(),
        "repeated open during failure backoff must not hammer external API: {asked:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unrelated_unreadable_settings_do_not_block_account_cursor_cleanup() {
    let (mut acme, bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.has_user_id(Some("user-a"));
    acme.signs_in_as(Some("alice@acme.dev")).await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "cursor-a", "tone": "warn"}),
    );
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };

    poll_page_glance(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();
    let looked = look_account(&acme, None).await;
    assert!(matches!(looked.is, Saw::View(_)));
    assert_eq!(
        acme.gateway
            .with(|core| views::seen_latest(&core.view(), home_key))
            .as_deref(),
        Some("cursor-a")
    );

    let db = rusqlite::Connection::open(bench.database()).unwrap();
    db.execute(
        "INSERT INTO settings (kind, id, json) VALUES ('extension_repository', 'broken/repo', '{')",
        [],
    )
    .unwrap();
    drop(db);

    let reopened = bench.opened_again_online();
    assert!(reopened.with(|core| core.view().has_unread_extensions()));
    assert_eq!(
        reopened
            .with(|core| views::seen_latest(&core.view(), home_key))
            .as_deref(),
        Some("cursor-a")
    );

    acme.gateway = reopened.clone();
    acme.has_user_id(Some("user-b"));
    acme.signs_in_as(Some("bob@acme.dev")).await;
    assert_eq!(
        reopened.with(|core| views::seen_latest(&core.view(), home_key)),
        None,
        "unrelated corrupt repository setting must not block account cursor cleanup"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn account_switch_between_render_and_on_page_opened_does_not_mark_new_account_seen() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.has_user_id(Some("user-a"));
    acme.signs_in_as(Some("alice@acme.dev")).await;
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };
    let alice_identity = acme
        .gateway
        .with(|core| views::page_identity(&core.view(), home_key))
        .unwrap();

    acme.has_user_id(Some("user-b"));
    acme.signs_in_as(Some("bob@acme.dev")).await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "bob-1", "tone": "warn"}),
    );
    acme.gateway
        .with(|core| app_opened(core, acme.laptop.id, Software::default()));
    poll_page_glance(acme.gateway.clone(), home_key.to_string())
        .await
        .unwrap();
    assert_eq!(
        acme.gateway.index().pages_unread.get(&home_key),
        Some(&PageUnread {
            tone: Some(Tone::Warn)
        })
    );

    acme.asked();
    on_page_opened(&acme.gateway, home_key, alice_identity);
    assert_eq!(
        acme.gateway
            .with(|core| views::seen_latest(&core.view(), home_key)),
        None,
        "render identity from alice must not mark bob's page seen"
    );
    assert_eq!(
        acme.gateway.index().pages_unread.get(&home_key),
        Some(&PageUnread {
            tone: Some(Tone::Warn)
        })
    );
    assert!(
        !acme
            .gateway
            .with(|core| views::has_pending_open_refresh(&core.view(), home_key))
    );
    assert!(acme.asked().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn stale_absent_after_extension_update_adding_glance_does_not_clear_new_dots() {
    let bench = Bench::new();
    let p1 = ProjectId::made_at(1);
    bench.gateway.set(project(p1, "api")).unwrap();
    let manifest = json!({
        "name": "evolving",
        "description": "Evolving",
        "extensions": {
            "tools.meh": {
                "api": API,
                "name": "Evolving",
                "page": {"name": "Evolving", "icon": "box", "of": "project"},
            }
        }
    })
    .to_string();
    let without_glance = r#"import { extension, ui } from "meh";
export default extension({
  page: {
    render: () => ui.text("v1 without glance"),
  },
});"#;
    bench.gateway.keeps(
        "own:evolving",
        Package::new(manifest.clone(), without_glance),
    );
    let ext: ExtensionId = "own:evolving".parse().unwrap();
    let key = PageKey::Project {
        project: p1,
        extension: ext,
        page: None,
    };
    let old_identity = bench
        .gateway
        .with(|core| views::page_identity(&core.view(), key))
        .unwrap();

    let with_glance = r#"import { extension, ui } from "meh";
export default extension({
  page: {
    glance: () => ({ latest: "v2-1", tone: "bad" }),
    render: () => ui.text("v2 with glance"),
  },
});"#;
    let hold1 = turns(&bench.gateway).for_a_look("own:evolving").await;
    let hold2 = turns(&bench.gateway).for_a_look("own:evolving").await;
    let stale_poll = tokio::spawn(poll_page_glance(bench.gateway.clone(), key.to_string()));
    meh_testing::until(
        async || {
            bench
                .gateway
                .with(|core| views::glances_cancel_receivers(&core.view()))
        },
        |count| *count > 0,
    )
    .await;

    bench
        .gateway
        .keeps("own:evolving", Package::new(manifest, with_glance));
    drop((hold1, hold2));

    let stale_next = meh_testing::soon(stale_poll).await.unwrap().unwrap();
    assert_eq!(
        stale_next,
        Next::Usual,
        "stale poll from pre-update version must not return Next::Never"
    );

    poll_page_glance(bench.gateway.clone(), key.to_string())
        .await
        .unwrap();
    assert_eq!(
        bench.gateway.index().pages_unread.get(&key),
        Some(&PageUnread {
            tone: Some(Tone::Bad)
        })
    );

    let applied = bench.gateway.with(|core| {
        views::mark_absent_if_current(
            &mut core.view(),
            ext,
            None,
            &old_identity.mark,
            old_identity.installation.as_deref(),
        )
    });
    assert!(
        !applied,
        "stale Absent for old package mark must be rejected after extension update"
    );
    assert_eq!(
        bench.gateway.index().pages_unread.get(&key),
        Some(&PageUnread {
            tone: Some(Tone::Bad)
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_sqlite_cursor_write_does_not_leave_pending_open_refresh_stuck() {
    let (acme, bench) = Acme::opens().await;
    acme.keeps(glance_package());
    acme.signs_in().await;
    acme.says(
        "https://acme.dev/glance",
        200,
        None,
        json!({"latest": "v1", "tone": "warn"}),
    );
    acme.gateway
        .with(|core| app_opened(core, acme.laptop.id, Software::default()));
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };

    let current_gen = acme
        .gateway
        .with(|core| views::page_generation(&core.view(), home_key));
    let recorded = acme.gateway.with(|core| {
        views::record_glance(
            &mut core.view(),
            home_key,
            current_gen,
            Some(meh_proto::ui::PageGlance {
                latest: Some("v1".into()),
                unread: None,
                tone: Some(Tone::Warn),
            }),
            0,
        )
    });
    assert!(recorded);
    assert_eq!(
        acme.gateway.index().pages_unread.get(&home_key),
        Some(&PageUnread {
            tone: Some(Tone::Warn)
        })
    );

    let db = rusqlite::Connection::open(bench.database()).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_page_seen BEFORE INSERT ON page_seen
         BEGIN
             SELECT RAISE(ABORT, 'disk full');
         END;",
    )
    .unwrap();
    drop(db);

    let looked = look_account(&acme, None).await;
    assert!(matches!(looked.is, Saw::View(_)));
    assert!(
        !acme
            .gateway
            .with(|core| views::has_pending_open_refresh(&core.view(), home_key)),
        "failed SQLite cursor write must not leave pending_open_refresh stuck"
    );
    assert_eq!(
        acme.gateway
            .with(|core| views::seen_latest(&core.view(), home_key)),
        None
    );

    let db = rusqlite::Connection::open(bench.database()).unwrap();
    db.execute_batch("DROP TRIGGER fail_page_seen;").unwrap();
    drop(db);

    let looked_again = look_account(&acme, None).await;
    assert!(matches!(looked_again.is, Saw::View(_)));
    meh_testing::until(
        async || {
            acme.gateway
                .with(|core| !views::has_pending_open_refresh(&core.view(), home_key))
        },
        |done| *done,
    )
    .await;
    assert_eq!(
        acme.gateway
            .with(|core| views::seen_latest(&core.view(), home_key))
            .as_deref(),
        Some("v1")
    );
    assert_eq!(acme.gateway.index().pages_unread.get(&home_key), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn absent_poll_completing_after_extension_update_does_not_retire_updated_job() {
    let (acme, _bench) = Acme::opens().await;
    let without_glance = acting(
        r#"import { extension, ui, type AccountPage } from "meh";
export default extension<AccountPage>({
  page: {
    render: () => ui.text("Account page body"),
  },
});"#,
        |its| {
            its["api"] = json!(API);
            its["page"] = json!({"name": "Home", "icon": "box", "of": "account"});
        },
    );
    acme.keeps(without_glance);
    acme.signs_in().await;
    acme.gateway
        .with(|core| app_opened(core, acme.laptop.id, Software::default()));
    let home_key = PageKey::Account {
        extension: acme.id,
        page: None,
    };
    let job_key = JobKey::new(JobKind::PageGlances, home_key.to_string());

    let begun = acme
        .gateway
        .with(|core| core.view().work(|work| work.begin(&acme.gateway, now_ms())));
    assert!(
        begun.iter().any(|it| it.key == job_key),
        "initial poll job should begin before absence is discovered"
    );

    let outcome = poll_page(acme.gateway.clone(), home_key.to_string()).await;
    assert!(matches!(outcome, Ok(Next::Usual)));

    acme.keeps(glance_package());

    acme.gateway.with(|core| {
        core.view()
            .work(|work| work.ended(&job_key, End::Did(outcome), now_ms()));
    });

    let begun_after = acme
        .gateway
        .with(|core| core.view().work(|work| work.begin(&acme.gateway, now_ms())));
    assert!(
        begun_after.iter().any(|it| it.key == job_key),
        "updated extension's poll job must stay wanted and immediately due after old absent run ends"
    );
}
