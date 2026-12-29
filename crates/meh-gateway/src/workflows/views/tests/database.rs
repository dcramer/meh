use super::*;
use crate::{
    Keep, While,
    components::extensions::{
        self, DbKey, DbPool, PoolError, delete_extension_databases, files_for_device, get_package,
        without_newer_for,
    },
};
use meh_extension_db::RenderBudget;
use meh_extensions::DbAsk;
use meh_link::api::{extensions::GetExtensionPackage, settings::Change};
use meh_proto::extension::{API, ExtensionId, Migration, PageSource, SERVERS};
use std::collections::BTreeMap;

fn db_package(migrations: Vec<Migration>, code: &str, with_html: bool) -> Package {
    let mut pkg = acting(code, |its| {
        its["api"] = json!(API);
        its["page"] = json!({"name": "Cache", "icon": "box", "of": "account"});
        its["scopes"] = match with_html {
            true => json!({"database": true, "html": true}),
            false => json!({"database": true}),
        };
    });
    pkg.migrations = migrations;
    if with_html {
        pkg.view =
            PageSource::of(Some("<p id=\"db\"></p>".into()), Some("export {};".into())).unwrap();
    }
    pkg
}

fn step_1() -> Migration {
    Migration {
        name: "001_init.sql".to_owned(),
        sql: "CREATE TABLE cache (id INTEGER PRIMARY KEY, label TEXT NOT NULL);".into(),
    }
}

fn step_2() -> Migration {
    Migration {
        name: "002_tag.sql".to_owned(),
        sql: "ALTER TABLE cache ADD COLUMN tag TEXT NOT NULL DEFAULT 'upgraded';".into(),
    }
}

const CACHING_PAGE: &str = r#"import { extension, ui, type AccountPage } from "meh";
export default extension<AccountPage>({
  page: {
    async render({ account, get, db }, at) {
      if (!account.signed_in) return ui.text("Sign in");
      if (at === "mixed") {
        const [remote, local] = await Promise.all([
          get<{ label: string }>("https://acme.dev/one"),
          db.query<{ label: string }>("SELECT label FROM cache ORDER BY id"),
        ]);
        return ui.text(`${remote.label}|${local.map((r) => r.label).join(",")}`);
      }
      if (at === "slow_db_and_http") {
        const [remote, count] = await Promise.all([
          get<{ label: string }>("https://acme.dev/fast"),
          db.query<{ n: number }>(
            "WITH RECURSIVE c(x) AS (VALUES(1) UNION ALL SELECT x + 1 FROM c WHERE x < 50000) SELECT COUNT(*) AS n FROM c",
          ),
        ]);
        return ui.text(`${remote.label}:${count[0].n}`);
      }
      if (at === "wait_then_write") {
        await get("https://acme.dev/hold");
        await db.exec("INSERT INTO cache (id, label) VALUES (99, 'late')");
        return ui.text("wrote");
      }
      let rows = await db.query<{ id: number; label: string }>("SELECT id, label FROM cache ORDER BY id");
      if (rows.length === 0) {
        const remote = await get<{ id: number; label: string }[]>("https://acme.dev/items");
        await db.batch(
          remote.map((item) => ({
            sql: "INSERT INTO cache (id, label) VALUES (?1, ?2)",
            params: [item.id, item.label],
          })),
        );
        rows = await db.query<{ id: number; label: string }>("SELECT id, label FROM cache ORDER BY id");
      }
      return ui.text(rows.map((r) => `${r.id}:${r.label}`).join(","));
    },
  },
});"#;

async fn look_account_page(acme: &Acme, at: Option<Value>) -> Result<Looked> {
    let asked = LookAtPage {
        extension: acme.id.as_str().to_owned(),
        page: None,
        of: PageOf::Account,
        at,
        page_hash: None,
        supports_prompt: false,
        supports_destination: false,
        reload: false,
    };
    meh_testing::soon(look_at_page(acme.gateway.clone(), acme.caller(), asked)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn account_page_caches_in_sqlite_isolates_accounts_and_upgrades_warm_pool() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(db_package(vec![step_1()], CACHING_PAGE, false));
    acme.has_user_id(Some("user-a"));
    acme.signs_in_as(Some("alice@acme.dev")).await;
    acme.says(
        "https://acme.dev/items",
        200,
        None,
        json!([{"id": 1, "label": "Alpha"}]),
    );
    acme.says("https://acme.dev/one", 200, None, json!({"label": "Fresh"}));
    acme.says("https://acme.dev/fast", 200, None, json!({"label": "Fast"}));

    let first = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(first), "1:Alpha");
    assert_eq!(acme.asked().len(), 1);

    let second = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(second), "1:Alpha");
    assert_eq!(acme.asked().len(), 0);

    let mixed = look_account_page(&acme, Some(json!("mixed")))
        .await
        .unwrap();
    assert_eq!(says(mixed), "Fresh|Alpha");
    assert_eq!(acme.asked().len(), 1);

    let parallel = look_account_page(&acme, Some(json!("slow_db_and_http")))
        .await
        .unwrap();
    assert_eq!(says(parallel), "Fast:50000");

    let upgraded_code = r#"import { extension, ui, type AccountPage } from "meh";
export default extension<AccountPage>({
  page: {
    async render({ db }) {
      const rows = await db.query<{ id: number; label: string; tag: string }>(
        "SELECT id, label, tag FROM cache ORDER BY id",
      );
      return ui.text(rows.map((r) => `${r.id}:${r.label}:${r.tag}`).join(","));
    },
  },
});"#;
    acme.keeps(db_package(vec![step_1(), step_2()], upgraded_code, false));
    let upgraded = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(upgraded), "1:Alpha:upgraded");

    acme.keeps(db_package(vec![step_1()], CACHING_PAGE, false));
    acme.has_user_id(Some("user-b"));
    acme.signs_in_as(Some("bob@acme.dev")).await;
    acme.says(
        "https://acme.dev/items",
        200,
        None,
        json!([{"id": 2, "label": "Beta"}]),
    );
    let bob = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(bob), "2:Beta");
}

#[tokio::test(flavor = "multi_thread")]
async fn revocation_during_in_flight_or_queued_render_refuses_db_write() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(db_package(vec![step_1()], CACHING_PAGE, false));
    acme.signs_in().await;
    acme.says("https://acme.dev/hold", 200, None, json!({"ok": true}));
    acme.says("https://acme.dev/items", 200, None, json!([]));

    acme.holds_its_answers();
    let in_flight = tokio::spawn({
        let gateway = acme.gateway.clone();
        let caller = acme.caller();
        let extension = acme.id.as_str().to_owned();
        async move {
            look_at_page(
                gateway,
                caller,
                LookAtPage {
                    extension,
                    page: None,
                    of: PageOf::Account,
                    at: Some(json!("wait_then_write")),
                    page_hash: None,
                    supports_prompt: false,
                    supports_destination: false,
                    reload: false,
                },
            )
            .await
        }
    });
    acme.is_asked_for("https://acme.dev/hold").await;
    acme.signs_out().await;
    acme.answers_again();
    let res = meh_testing::soon(in_flight).await.unwrap();
    if let Ok(looked) = res {
        assert!(matches!(looked.is, Saw::Failed(_)), "{looked:?}");
    }

    acme.signs_in().await;
    acme.keeps(db_package(vec![step_1()], CACHING_PAGE, false));
    let no_db_code = r#"import { extension, ui, type AccountPage } from "meh";
export default extension<AccountPage>({
  page: {
    async render({ db }) {
      await db.query("SELECT 1");
      return ui.text("ok");
    },
  },
});"#;
    let no_scope = acting(no_db_code, |its| {
        its["api"] = json!(API);
        its["page"] = json!({"name": "Cache", "icon": "box", "of": "account"});
        its["scopes"] = json!({});
    });
    acme.keeps(no_scope);
    let refused = look_account_page(&acme, None).await.unwrap();
    assert!(
        says(refused).contains("scopes.database"),
        "removing scopes.database must refuse db access"
    );

    acme.keeps(db_package(vec![step_1()], CACHING_PAGE, false));
    acme.signs_in_for(0).await;
    let expired = acme.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                if let Some(account) = state.accounts.get_mut(&acme.id) {
                    account.is_over = true;
                }
                Ok(())
            })
        })
    });
    expired.unwrap();
    let err = look_account_page(&acme, None).await.unwrap_err();
    assert!(err.to_string().contains("sign in again"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn stale_revision_cannot_downgrade_upgraded_db_and_revocation_cannot_resurrect_file() {
    let folder = meh_testing::TestDir::new();
    let pool = DbPool::new(folder.as_path());
    let ext: ExtensionId = "own:race-ext".parse().unwrap();
    let key = DbKey::account(ext, "inst".to_owned(), "gen".to_owned());

    pool.sync_live([(key.clone(), "rev1".to_owned())].into(), true);
    let mut budget = RenderBudget::default();
    pool.run_account(
        &key,
        "rev1",
        &[step_1()],
        &DbAsk::DbExec {
            sql: "INSERT INTO cache (id, label) VALUES (1, 'v1')".to_owned(),
            params: vec![],
        },
        &mut budget,
        None,
    )
    .unwrap();

    pool.sync_live([(key.clone(), "rev2".to_owned())].into(), true);
    let upgraded = pool
        .run_account(
            &key,
            "rev2",
            &[step_1(), step_2()],
            &DbAsk::DbQuery {
                sql: "SELECT id, label, tag FROM cache".to_owned(),
                params: vec![],
            },
            &mut budget,
            None,
        )
        .unwrap();
    assert_eq!(
        upgraded,
        json!([{"id": 1, "label": "v1", "tag": "upgraded"}])
    );

    let stale = pool
        .run_account(
            &key,
            "rev1",
            &[step_1()],
            &DbAsk::DbQuery {
                sql: "SELECT id, label FROM cache".to_owned(),
                params: vec![],
            },
            &mut budget,
            None,
        )
        .unwrap_err();
    assert!(matches!(stale, PoolError::Stale), "{stale}");

    let still_v2 = pool
        .run_account(
            &key,
            "rev2",
            &[step_1(), step_2()],
            &DbAsk::DbQuery {
                sql: "SELECT id, label, tag FROM cache".to_owned(),
                params: vec![],
            },
            &mut budget,
            None,
        )
        .unwrap();
    assert_eq!(
        still_v2,
        json!([{"id": 1, "label": "v1", "tag": "upgraded"}])
    );

    assert!(key.path_in(folder.as_path()).exists());
    pool.sync_live(BTreeMap::new(), true);
    pool.prune_orphans_on_disk();
    assert!(!key.path_in(folder.as_path()).exists());

    let revoked = pool
        .run_account(
            &key,
            "rev2",
            &[step_1(), step_2()],
            &DbAsk::DbQuery {
                sql: "SELECT 1 AS x".to_owned(),
                params: vec![],
            },
            &mut budget,
            None,
        )
        .unwrap_err();
    assert!(matches!(revoked, PoolError::Revoked), "{revoked}");
    assert!(
        !key.path_in(folder.as_path()).exists(),
        "revoked checkout must never recreate deleted DB file"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn api_19_html_page_keeps_html_api_17_and_serves_projected_packages_to_older_workers() {
    let (acme, _bench) = Acme::opens().await;
    let code = r#"import { extension, ui, type AccountPage } from "meh";
export default extension<AccountPage>({
  page: {
    async render({ db }) {
      await db.exec("INSERT OR REPLACE INTO cache (id, label) VALUES (1, 'hi')");
      const rows = await db.query("SELECT label FROM cache");
      return ui.html({ data: rows });
    },
  },
});"#;
    let mut pkg = db_package(vec![step_1()], code, true);
    let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/server.mjs"]});
    pkg.files.insert(
        SERVERS.to_owned(),
        json!({"mcpServers": {"acme": server}}).to_string().into(),
    );
    pkg.files
        .insert("server.mjs".to_owned(), "x".repeat(30 * 1024).into());
    pkg.migrations[0].sql = format!(
        "CREATE TABLE cache (id INTEGER PRIMARY KEY, label TEXT); -- {}",
        "y".repeat(45 * 1024)
    )
    .into();
    acme.keeps(pkg);
    acme.signs_in().await;

    let looked = look_account_page(&acme, None).await.unwrap();
    let page = looked.page.unwrap();
    assert_eq!(page.api, 17);
    assert_eq!(page.data, json!([{"label": "hi"}]));

    acme.gateway.with(|core| {
        let view = core.view();
        let mut state17 = extensions::with_files(&view, view.index().state.clone());
        let wire19 = serde_json::to_string(&state17.extensions[acme.id.as_str()]).unwrap();
        assert!(!wire19.contains("CREATE TABLE"));
        without_newer_for(&view, &mut state17, 17);
        let kept17 = &state17.extensions[acme.id.as_str()];
        assert!(kept17.is_known_to(17));
        assert!(kept17.package().unwrap().to_fetch.is_none());
        assert!(!state17.extensions_off.contains(acme.id.as_str()));

        let mut state18 = extensions::with_files(&view, view.index().state.clone());
        without_newer_for(&view, &mut state18, 18);
        let kept18 = &state18.extensions[acme.id.as_str()];
        assert!(kept18.is_known_to(18));
        assert!(!state18.extensions_off.contains(acme.id.as_str()));
    });

    let mut huge_pkg = db_package(vec![step_1()], code, false);
    huge_pkg.files.insert(
        SERVERS.to_owned(),
        json!({"mcpServers": {"acme": server}}).to_string().into(),
    );
    huge_pkg.files.insert(
        "server.mjs".to_owned(),
        "z".repeat(Package::LARGEST_SENT_WHOLE + 2048).into(),
    );
    acme.keeps(huge_pkg);

    let mark18 = acme.gateway.with(|core| {
        let view = core.view();
        let mut state18 = extensions::with_files(&view, view.index().state.clone());
        without_newer_for(&view, &mut state18, 18);
        let kept18 = &state18.extensions[acme.id.as_str()];
        assert!(kept18.is_known_to(18));
        assert!(kept18.package().unwrap().to_fetch.is_some());
        kept18.mark.clone()
    });

    let worker = acme.gateway.admits_worker(acme.gateway.id()).unwrap();
    let downloaded = files_for_device(acme.gateway.clone(), worker, mark18.clone())
        .await
        .unwrap();
    let whole18: Package = serde_json::from_slice(&downloaded).unwrap();
    assert!(whole18.to_fetch.is_none());
    assert!(whole18.migrations.is_empty());
    assert_eq!(whole18.mark(), mark18);
    assert_eq!(
        whole18.files.get("server.mjs").map(|s| s.len()),
        Some(Package::LARGEST_SENT_WHOLE + 2048)
    );

    let file18 = get_package(
        acme.gateway.clone(),
        acme.caller(),
        GetExtensionPackage {
            mark: mark18.clone(),
        },
    )
    .await
    .unwrap();
    let got18: Package = serde_json::from_slice(&file18.bytes.0).unwrap();
    assert!(got18.to_fetch.is_none());
    assert!(got18.migrations.is_empty());
    assert_eq!(got18.mark(), mark18);
}

#[tokio::test(flavor = "multi_thread")]
async fn post_commit_cleanup_removes_orphans_only_after_commit() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(db_package(vec![step_1()], CACHING_PAGE, false));
    acme.signs_in().await;
    acme.says(
        "https://acme.dev/items",
        200,
        None,
        json!([{"id": 1, "label": "Persist"}]),
    );
    assert_eq!(
        says(look_account_page(&acme, None).await.unwrap()),
        "1:Persist"
    );

    let db_dir = acme.gateway.folder().join("extension-dbs");
    let count_dbs = || {
        std::fs::read_dir(&db_dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.path().extension().is_some_and(|e| e == "db"))
                    .count()
            })
            .unwrap_or(0)
    };
    assert_eq!(count_dbs(), 1);

    let rolled_back: Result<()> = acme.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.set(&Change::RemoveExtension {
                extension: acme.id.as_str().to_owned(),
            })?;
            Err(crate::shared::account::refused("abort save"))
        })
    });
    assert!(rolled_back.is_err());
    assert_eq!(
        count_dbs(),
        1,
        "failed save must not delete extension DB files"
    );

    acme.removes();
    assert_eq!(count_dbs(), 0, "committed removal prunes orphan DB files");

    let pool = DbPool::new(acme.gateway.folder());
    let ext: ExtensionId = "own:orphan-ext".parse().unwrap();
    let orphan_key = DbKey::account(ext, "inst".to_owned(), "gen".to_owned());
    let mut budget = RenderBudget::default();
    pool.run_account(
        &orphan_key,
        "m1",
        &[step_1()],
        &DbAsk::DbQuery {
            sql: "SELECT 1 AS x".to_owned(),
            params: vec![],
        },
        &mut budget,
        None,
    )
    .unwrap();
    assert_eq!(count_dbs(), 1);
    delete_extension_databases(acme.gateway.folder());
    assert!(!db_dir.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn unread_settings_track_revisions_without_pruning_and_failed_recreate_resets_slot() {
    let folder = meh_testing::TestDir::new();
    let pool = DbPool::new(folder.as_path());
    let ext: ExtensionId = "own:unread-ext".parse().unwrap();
    let key = DbKey::account(ext, "inst".to_owned(), "gen".to_owned());
    let orphan = DbKey::account(ext, "old-inst".to_owned(), "old-gen".to_owned());
    let orphan_path = orphan.path_in(folder.as_path());
    std::fs::create_dir_all(orphan_path.parent().unwrap()).unwrap();
    std::fs::write(&orphan_path, b"keep-while-unread").unwrap();

    assert!(!pool.sync_live([(key.clone(), "rev1".to_owned())].into(), false));
    assert!(pool.take_pending_prune().is_none());
    let mut budget = RenderBudget::default();
    pool.run_account(
        &key,
        "rev1",
        &[step_1()],
        &DbAsk::DbExec {
            sql: "INSERT INTO cache (id, label) VALUES (1, 'v1')".to_owned(),
            params: vec![],
        },
        &mut budget,
        None,
    )
    .unwrap();

    assert!(!pool.sync_live([(key.clone(), "rev2".to_owned())].into(), false));
    assert!(pool.take_pending_prune().is_none());
    assert!(orphan_path.exists());
    let upgraded = pool
        .run_account(
            &key,
            "rev2",
            &[step_1(), step_2()],
            &DbAsk::DbQuery {
                sql: "SELECT id, label, tag FROM cache".to_owned(),
                params: vec![],
            },
            &mut budget,
            None,
        )
        .unwrap();
    assert_eq!(
        upgraded,
        json!([{"id": 1, "label": "v1", "tag": "upgraded"}])
    );

    let stale = pool
        .run_account(
            &key,
            "rev1",
            &[step_1()],
            &DbAsk::DbQuery {
                sql: "SELECT id, label FROM cache".to_owned(),
                params: vec![],
            },
            &mut budget,
            None,
        )
        .unwrap_err();
    assert!(matches!(stale, PoolError::Stale), "{stale}");

    assert!(pool.sync_live([(key.clone(), "rev2".to_owned())].into(), true));
    let prune = pool.take_pending_prune().unwrap();
    prune.prune_orphans_on_disk();
    assert!(!orphan_path.exists());

    let edited_step_1 = Migration {
        name: "001_init.sql".to_owned(),
        sql: "CREATE TABLE cache (id INTEGER PRIMARY KEY, label TEXT NOT NULL, extra INT);".into(),
    };
    let broken_step_2 = Migration {
        name: "002_fail.sql".to_owned(),
        sql: "INSERT INTO nonexistent_table VALUES (1);".into(),
    };
    pool.sync_live([(key.clone(), "rev3-broken".to_owned())].into(), true);
    let broken = pool
        .run_account(
            &key,
            "rev3-broken",
            &[edited_step_1, broken_step_2],
            &DbAsk::DbQuery {
                sql: "SELECT * FROM cache".to_owned(),
                params: vec![],
            },
            &mut budget,
            None,
        )
        .unwrap_err();
    assert!(matches!(broken, PoolError::Db(_)), "{broken}");

    pool.sync_live([(key.clone(), "rev2".to_owned())].into(), true);
    let recovered = pool
        .run_account(
            &key,
            "rev2",
            &[step_1(), step_2()],
            &DbAsk::DbQuery {
                sql: "SELECT id, label, tag FROM cache".to_owned(),
                params: vec![],
            },
            &mut budget,
            None,
        )
        .unwrap();
    assert_eq!(recovered, json!([]));
}
