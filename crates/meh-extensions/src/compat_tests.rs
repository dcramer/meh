use super::{tests::signed_in, *};
use meh_proto::extension;

#[tokio::test]
async fn bundled_sentry_downgrades_cleanly_to_api_18_and_19() {
    let empty = async |ask| {
        Ok(match ask {
            Ask::Account(OfAccount::Get { .. }) => {
                json!({"status": 200, "json": [], "requests": 1})
            }
            Ask::Cache(CacheAsk::CacheGet { .. }) => json!({"hit": false}),
            Ask::Cache(_) => Value::Null,
            _ => json!([]),
        })
    };
    let its = signed_in();
    let package = meh_bundle::package("sentry");
    let kept = extension::InstalledExtension::without_files(&package).with_files_of(&package);
    let current = Extension::read(&package).unwrap();

    let shown = async |it: &Extension| {
        let page = it
            .page_of_account(&its, None, Value::Null, false, empty)
            .await
            .unwrap();
        let settings = it.settings(&its, None, empty).await.unwrap();
        (format!("{page:?}"), format!("{settings:?}"))
    };
    let expected = shown(&current).await;

    let files_size: usize = package
        .files
        .iter()
        .map(|(path, text)| path.len() + text.len())
        .sum();
    let base_size = package.manifest.len() + package.code.len() + files_size;
    assert!(
        base_size > Package::LARGEST_SENT_WHOLE,
        "sentry package size ({base_size}) should exceed LARGEST_SENT_WHOLE"
    );

    assert_eq!(kept.as_known_to(17), None);
    assert_eq!(kept.package_known_to(17), None);

    for api in [18, 19] {
        let projected = kept.as_known_to(api).unwrap();
        assert!(projected.is_known_to(api), "api {api}");
        let ours = extension::ours_in(&projected.manifest).unwrap();
        assert!(ours.widgets.is_empty(), "api {api}");
        assert!(ours.page_of_its_account().is_some(), "api {api}");
        assert!(ours.settings.is_some(), "api {api}");
        assert!(projected.service.is_some(), "api {api}");
        assert!(!ours.commands.is_empty(), "api {api}");
        let downgraded = kept.package_known_to(api).unwrap();
        if api == 19 {
            assert!(!ours.pages.is_empty(), "api 19");
        } else {
            assert!(ours.pages.is_empty(), "api 18");
        }

        let ext = Extension::read(&downgraded).unwrap();
        assert_eq!(shown(&ext).await, expected, "api {api}");
    }
}

#[tokio::test]
async fn sentry_traces_handles_budget_exhaustion_and_retry_reuses_cached_metadata() {
    use crate::cache::{CacheBudget, MemoryCache, now_ms};
    use meh_proto::extension::PageId;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    fn find_nothing(v: &Value) -> Option<&Value> {
        if v["view"] == "nothing" {
            return Some(v);
        }
        if let Some(body) = v.get("body")
            && let Some(found) = find_nothing(body)
        {
            return Some(found);
        }
        v["children"].as_array()?.iter().find_map(find_nothing)
    }

    fn find_row<'a>(v: &'a Value, title: &str) -> Option<&'a Value> {
        if v["view"] == "rows"
            && let Some(row) = v["rows"]
                .as_array()?
                .iter()
                .find(|r| r["title"].as_str() == Some(title))
        {
            return Some(row);
        }
        if let Some(body) = v.get("body")
            && let Some(found) = find_row(body, title)
        {
            return Some(found);
        }
        v["children"]
            .as_array()?
            .iter()
            .find_map(|c| find_row(c, title))
    }

    let package = meh_bundle::package("sentry");
    let ext = Extension::read(&package).unwrap();
    let its = signed_in();
    let traces: PageId = "traces".parse().unwrap();

    let cache = Arc::new(Mutex::new(MemoryCache::new()));
    let run_cache = |cache: Arc<Mutex<MemoryCache>>, cache_ask: CacheAsk| {
        let mut cache = cache.lock().unwrap();
        let mut b = CacheBudget::default();
        cache.run(&cache_ask, Some(&mut b), now_ms())
    };

    let first_budget = Arc::new(AtomicUsize::new(0));
    let render1 = ext
        .page_of_account(&its, Some(traces), Value::Null, false, |ask| {
            let cache = Arc::clone(&cache);
            let used = Arc::clone(&first_budget);
            async move {
                match ask {
                    Ask::Cache(cache_ask) => run_cache(cache, cache_ask),
                    Ask::Account(OfAccount::Get { url, .. }) => {
                        if url.ends_with("/organizations/") {
                            used.fetch_add(1, Ordering::SeqCst);
                            Ok(json!({
                                "status": 200,
                                "json": [{"slug": "acme", "links": {"regionUrl": "https://us.sentry.io"}}],
                                "requests": 1,
                            }))
                        } else if url.contains("/projects/?") {
                            used.fetch_add(10, Ordering::SeqCst);
                            Ok(json!({
                                "status": 200,
                                "json": [{"id": "101", "slug": "api", "name": "API"}],
                                "requests": 10,
                            }))
                        } else if url.contains("/environments/") {
                            used.fetch_add(8, Ordering::SeqCst);
                            Ok(json!({"status": 200, "json": [{"name": "prod"}], "requests": 8}))
                        } else {
                            let n = used.fetch_add(1, Ordering::SeqCst) + 1;
                            if n > 20 {
                                Err("it can ask 20 times for each drawing".to_owned())
                            } else {
                                Ok(json!({"status": 200, "json": {"data": []}, "requests": 1}))
                            }
                        }
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();

    let view1 = serde_json::to_value(&render1.view).unwrap();
    assert_eq!(
        find_nothing(&view1).unwrap()["title"],
        "Too many pages at once"
    );
    let mut retry_at = find_row(&view1, "Retry").unwrap()["open"].clone();
    assert!(retry_at.is_object());
    retry_at["retry"] = json!(1);

    let retry_reqs = Arc::new(AtomicUsize::new(0));
    let meta_hits = Arc::new(AtomicUsize::new(0));
    let render2 = ext
        .page_of_account(&its, Some(traces), retry_at, false, |ask| {
            let cache = Arc::clone(&cache);
            let reqs = Arc::clone(&retry_reqs);
            let meta = Arc::clone(&meta_hits);
            async move {
                match ask {
                    Ask::Cache(cache_ask) => run_cache(cache, cache_ask),
                    Ask::Account(OfAccount::Get { url, .. }) => {
                        reqs.fetch_add(1, Ordering::SeqCst);
                        if url.ends_with("/organizations/")
                            || url.contains("/projects/?")
                            || url.contains("/environments/")
                        {
                            meta.fetch_add(1, Ordering::SeqCst);
                            return Err("retry must reuse cached metadata".to_owned());
                        }
                        if url.contains("/events-timeseries/") {
                            return Ok(
                                json!({"status": 200, "json": {"timeSeries": []}, "requests": 1}),
                            );
                        }
                        if url.contains("is_transaction%3A1")
                            && !url.contains("pageload%2Cnavigation%5D")
                            && !url.contains("!span.status%3A")
                            && !url.contains("has%3Arelease")
                        {
                            return Ok(json!({
                                "status": 200,
                                "json": {"data": [{
                                    "transaction": "GET /health",
                                    "span.op": "http.server",
                                    "count()": 100,
                                    "p50(span.duration)": 20,
                                    "p75(span.duration)": 30,
                                    "p95(span.duration)": 50,
                                    "sum(span.duration)": 2500
                                }]},
                                "requests": 1,
                            }));
                        }
                        Ok(json!({"status": 200, "json": {"data": []}, "requests": 1}))
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();

    let view2 = serde_json::to_value(&render2.view).unwrap();
    assert!(find_row(&view2, "GET /health").is_some());
    assert_eq!(
        meta_hits.load(Ordering::SeqCst),
        0,
        "Retry must reuse cached metadata"
    );
    assert!(
        retry_reqs.load(Ordering::SeqCst) <= 10,
        "Retry should only fetch spans"
    );

    let cache_meta_fail = Arc::new(Mutex::new(MemoryCache::new()));
    let meta_fail = ext
        .page_of_account(&its, Some(traces), Value::Null, false, |ask| {
            let cache = Arc::clone(&cache_meta_fail);
            async move {
                match ask {
                    Ask::Cache(cache_ask) => run_cache(cache, cache_ask),
                    Ask::Account(OfAccount::Get { .. }) => {
                        Err("us.sentry.io has more than meh reads at once".to_owned())
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();
    let meta_view = serde_json::to_value(&meta_fail.view).unwrap();
    assert_eq!(
        find_nothing(&meta_view).unwrap()["title"],
        "Too many pages in Sentry"
    );
    assert!(find_row(&meta_view, "Retry").is_none());

    let cache_cum = Arc::new(Mutex::new(MemoryCache::new()));
    let cum_reqs = Arc::new(AtomicUsize::new(0));
    let cum1 = ext
        .page_of_account(&its, Some(traces), Value::Null, false, |ask| {
            let cache = Arc::clone(&cache_cum);
            let used = Arc::clone(&cum_reqs);
            async move {
                match ask {
                    Ask::Cache(cache_ask) => run_cache(cache, cache_ask),
                    Ask::Account(OfAccount::Get { url, .. }) => {
                        if url.ends_with("/organizations/") {
                            used.fetch_add(1, Ordering::SeqCst);
                            Ok(json!({
                                "status": 200,
                                "json": [{"slug": "acme", "links": {"regionUrl": "https://us.sentry.io"}}],
                                "requests": 1,
                            }))
                        } else if url.contains("/projects/?") {
                            used.fetch_add(12, Ordering::SeqCst);
                            Ok(json!({
                                "status": 200,
                                "json": [{"id": "101", "slug": "api", "name": "API"}],
                                "requests": 12,
                            }))
                        } else {
                            Err("it can ask 20 times for each drawing".to_owned())
                        }
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();
    let cum1_view = serde_json::to_value(&cum1.view).unwrap();
    assert_eq!(
        find_nothing(&cum1_view).unwrap()["title"],
        "Too many pages at once"
    );
    let mut cum_retry = find_row(&cum1_view, "Retry").unwrap()["open"].clone();
    assert!(
        cum_retry.is_object(),
        "cumulative metadata exhaustion must offer Retry"
    );
    cum_retry["retry"] = json!(1);

    let cum_org_proj_hits = Arc::new(AtomicUsize::new(0));
    let cum2 = ext
        .page_of_account(&its, Some(traces), cum_retry, false, |ask| {
            let cache = Arc::clone(&cache_cum);
            let hits = Arc::clone(&cum_org_proj_hits);
            async move {
                match ask {
                    Ask::Cache(cache_ask) => run_cache(cache, cache_ask),
                    Ask::Account(OfAccount::Get { url, .. }) => {
                        if url.ends_with("/organizations/") || url.contains("/projects/?") {
                            hits.fetch_add(1, Ordering::SeqCst);
                            return Err("retry must reuse cached orgs and projects".to_owned());
                        }
                        if url.contains("/environments/") {
                            return Ok(
                                json!({"status": 200, "json": [{"name": "prod"}], "requests": 8}),
                            );
                        }
                        if url.contains("/events-timeseries/") {
                            return Ok(
                                json!({"status": 200, "json": {"timeSeries": []}, "requests": 1}),
                            );
                        }
                        if url.contains("is_transaction%3A1")
                            && !url.contains("pageload%2Cnavigation%5D")
                            && !url.contains("!span.status%3A")
                            && !url.contains("has%3Arelease")
                        {
                            return Ok(json!({
                                "status": 200,
                                "json": {"data": [{
                                    "transaction": "GET /ok",
                                    "span.op": "http.server",
                                    "count()": 10,
                                    "p50(span.duration)": 15,
                                    "p75(span.duration)": 20,
                                    "p95(span.duration)": 30,
                                    "sum(span.duration)": 180
                                }]},
                                "requests": 1,
                            }));
                        }
                        Ok(json!({"status": 200, "json": {"data": []}, "requests": 1}))
                    }
                    _ => Ok(json!([])),
                }
            }
        })
        .await
        .unwrap();
    let cum2_view = serde_json::to_value(&cum2.view).unwrap();
    assert!(find_row(&cum2_view, "GET /ok").is_some());
    assert_eq!(cum_org_proj_hits.load(Ordering::SeqCst), 0);
}
