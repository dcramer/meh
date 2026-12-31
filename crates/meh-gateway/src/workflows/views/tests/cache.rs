use super::*;
use crate::{
    Keep, While,
    components::extensions::{
        self, ExtensionCache, OwnCache, delete_extension_cache, namespace_for,
    },
};
use meh_extensions::{CacheAsk, CacheBudget};
use meh_link::api::settings::Change;
use meh_proto::extension::{API, ExtensionId};
use std::collections::BTreeSet;

fn cache_package(code: &str) -> Package {
    acting(code, |its| {
        its["api"] = json!(API);
        its["page"] = json!({"name": "Cache", "icon": "box", "of": "account"});
    })
}

const CACHING_PAGE: &str = r#"import { extension, ui, type AccountPage } from "meh";
export default extension<AccountPage>({
  page: {
    async render({ account, get, cache }, at) {
      if (!account.signed_in) return ui.text("Sign in");
      if (at === "mixed") {
        const [remote, local] = await Promise.all([
          get<{ label: string }>("https://acme.dev/one"),
          cache.get<{ id: number; label: string }[]>("items"),
        ]);
        return ui.text(`${remote.label}|${(local ?? []).map((r) => r.label).join(",")}`);
      }
      if (at === "no_cache") {
        return ui.text("plain");
      }
      let rows = await cache.get<{ id: number; label: string }[]>("items");
      if (!rows) {
        rows = await get<{ id: number; label: string }[]>("https://acme.dev/items");
        await cache.set("items", rows, { ttl_ms: 60_000 });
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
        supports_copy: false,
        reload: false,
    };
    meh_testing::soon(look_at_page(acme.gateway.clone(), acme.caller(), asked)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn account_page_caches_in_sqlite_isolates_accounts_and_prunes_on_sign_out() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(cache_package(CACHING_PAGE));
    acme.has_user_id(Some("user-a"));
    acme.signs_in_as(Some("alice@acme.dev")).await;
    acme.says(
        "https://acme.dev/items",
        200,
        None,
        json!([{"id": 1, "label": "Alpha"}]),
    );
    acme.says("https://acme.dev/one", 200, None, json!({"label": "Fresh"}));

    let first = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(first), "1:Alpha");
    assert_eq!(acme.asked().len(), 1);

    let second = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(second), "1:Alpha");
    assert_eq!(acme.asked().len(), 0, "second render must hit cache");

    let mixed = look_account_page(&acme, Some(json!("mixed")))
        .await
        .unwrap();
    assert_eq!(says(mixed), "Fresh|Alpha");
    assert_eq!(acme.asked().len(), 1);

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
    assert_eq!(acme.asked().len(), 1);

    let cache_path = acme.gateway.folder().join("extension-cache.db");
    assert!(cache_path.exists());

    acme.signs_out().await;
    let err = look_account_page(&acme, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("sign in first"), "{err}");

    acme.has_user_id(Some("user-b"));
    acme.signs_in_as(Some("bob@acme.dev")).await;
    acme.says(
        "https://acme.dev/items",
        200,
        None,
        json!([{"id": 3, "label": "Beta-Fresh"}]),
    );
    let bob_again = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(bob_again), "3:Beta-Fresh");
    assert_eq!(
        acme.asked().len(),
        1,
        "re-signing in after sign-out must not see previous session's cache"
    );

    delete_extension_cache(acme.gateway.folder());
    assert!(!cache_path.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn rolled_back_save_does_not_prune_live_cache() {
    let (acme, _bench) = Acme::opens().await;
    acme.keeps(cache_package(CACHING_PAGE));
    acme.has_user_id(Some("user-a"));
    acme.signs_in_as(Some("alice@acme.dev")).await;
    acme.says(
        "https://acme.dev/items",
        200,
        None,
        json!([{"id": 1, "label": "Keep"}]),
    );

    let first = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(first), "1:Keep");
    assert_eq!(acme.asked().len(), 1);

    let failed: Result<()> = acme.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.set(&Change::RemoveExtension {
                extension: acme.id.as_str().to_owned(),
            })?;
            extensions::fit(step)?;
            Err(crate::GatewayError::Worker("rolled back".into()))
        })
    });
    assert!(failed.is_err());

    let after = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(after), "1:Keep");
    assert_eq!(
        acme.asked().len(),
        0,
        "cache must remain intact after rolled-back transaction"
    );
}

#[test]
fn unread_extensions_suppress_orphan_pruning_and_legacy_dir_is_cleaned_on_load() {
    let dir = meh_testing::TestDir::new();
    let cache_path = dir.join("extension-cache.db");
    let cache = ExtensionCache::at(cache_path);
    let ext: ExtensionId = "own:toy".parse().unwrap();
    let live_ns = namespace_for(ext, "inst", "gen-1");
    let orphan_ns = namespace_for(ext, "inst", "gen-old");

    cache.sync_live([live_ns.clone(), orphan_ns.clone()].into(), true);
    let mut b = CacheBudget::default();
    for (ns, val) in [(&live_ns, "live"), (&orphan_ns, "orphan")] {
        cache
            .run(
                ns,
                &CacheAsk::CacheSet {
                    key: "k".into(),
                    value: json!(val),
                    ttl_ms: None,
                },
                &mut b,
            )
            .unwrap();
    }

    cache.sync_live(BTreeSet::from([live_ns.clone()]), false);
    assert!(cache.take_pending_prune().is_none());

    cache.sync_live(BTreeSet::from([live_ns.clone()]), true);
    cache.take_pending_prune().unwrap().prune_orphans();

    cache.sync_live([live_ns.clone(), orphan_ns.clone()].into(), false);
    assert_eq!(
        cache
            .run(&orphan_ns, &CacheAsk::CacheGet { key: "k".into() }, &mut b,)
            .unwrap(),
        json!({ "hit": false })
    );
    assert_eq!(
        cache
            .run(&live_ns, &CacheAsk::CacheGet { key: "k".into() }, &mut b,)
            .unwrap(),
        json!({ "hit": true, "value": "live" })
    );

    let legacy = dir.join("extension-dbs");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("old.db"), b"stale").unwrap();
    crate::GatewayStorage::new(dir.as_path()).delete_legacy_extension_dbs();
    assert!(!legacy.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn expired_sign_in_refuses_account_page_before_render() {
    let (acme, bench) = Acme::opens().await;
    acme.keeps(cache_package(CACHING_PAGE));
    acme.has_user_id(Some("user-a"));
    acme.signs_in_as(Some("alice@acme.dev")).await;
    acme.says(
        "https://acme.dev/items",
        200,
        None,
        json!([{"id": 1, "label": "Alpha"}]),
    );
    let first = look_account_page(&acme, None).await.unwrap();
    assert_eq!(says(first), "1:Alpha");
    assert_eq!(acme.asked().len(), 1);

    bench
        .edits(|state| {
            state.accounts.get_mut(&acme.id).unwrap().is_over = true;
        })
        .unwrap();

    let err = look_account_page(&acme, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("sign in again"), "{err}");
    assert_eq!(acme.asked().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_extension_has_one_cache_that_goes_with_it_and_is_empty_while_its_tried() {
    let render = r#"async render(thread) {
        const added = await thread.cache.add("first", thread.title);
        return ui.text(added ? "added" : "there already");
    }"#;
    let package = toy(&json!({"api": API}), render);
    let desk = Desk::with(package.clone());
    assert_eq!(desk.says().await, "added");
    assert_eq!(desk.says().await, "there already");

    desk.tries(&package);
    assert_eq!(desk.says().await, "added");
    assert_eq!(desk.says().await, "added");
    let (folder, agreed) = (None, None);
    desk.goes_on([EventKind::Trying { folder, agreed }]);
    assert_eq!(desk.says().await, "there already");

    let began_before = desk.gateway.with(|core| OwnCache::of(&core.view(), TOY));
    let get = CacheAsk::CacheGet {
        key: "first".into(),
    };
    assert!(began_before.run(get.clone()).await.is_ok());
    for on in [false, true] {
        let extension = TOY.to_owned();
        let turned = Change::TurnExtension { extension, on };
        desk.gateway.set(turned).unwrap();
    }
    assert_eq!(desk.says().await, "added");
    assert!(began_before.run(get).await.is_err());
}
