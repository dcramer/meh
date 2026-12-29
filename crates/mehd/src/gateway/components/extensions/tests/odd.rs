use crate::gateway::components::extensions::view_model::RequestedPermissions;
use meh_harness::fuzz_helpers as odd;
use meh_link::shared::State;
use meh_proto::extension::{API, InstalledExtension, Package, Place, ours_in};
use rand::seq::IndexedRandom;
use serde_json::{Value, json};

fn read(manifest: &str) -> Value {
    serde_json::from_str(manifest).unwrap()
}

fn is_where_it_says(url: &str, host: &str) {
    let its = url::Url::parse(url).unwrap_or_else(|why| panic!("{url}: {why}"));
    assert_eq!(
        (its.scheme(), its.host_str()),
        ("https", Some(host)),
        "{url}"
    );
    assert_eq!((its.username(), its.password()), ("", None), "{url}");
    assert_eq!((its.port(), its.fragment()), (None, None), "{url}");
}

fn leads_where_it_says(kept: &InstalledExtension) {
    let ours = ours_in(&kept.manifest).unwrap();
    let account = ours.account.iter().flat_map(|its| its.hosts());
    let provider = ours.provider.iter().flat_map(|its| its.hosts());
    for host in account.chain(provider) {
        is_where_it_says(&format!("https://{host}/"), host);
    }
    for place in ours.provider.iter().flat_map(|its| its.apis.values()) {
        is_where_it_says(place.url(), place.host());
    }
    if let Some(service) = &kept.service {
        is_where_it_says(&service.url, service.host());
    }
}

#[test]
fn whatever_a_manifest_says_an_older_one_never_wants_more() {
    let names: Vec<_> = meh_bundle::names().collect();
    let mut taken = 0;
    for seed in odd::SEEDS {
        let mut dice = odd::dice(seed);
        let package = meh_bundle::package(names.choose(&mut dice).unwrap());
        let mut manifest = read(&package.manifest);
        let ours = &mut manifest["extensions"]["tools.meh"];
        if seed % 3 == 0 {
            ours["api"] = json!(seed % u64::from(API) + 1);
        }
        if seed % 4 != 0 {
            odd::spoil(ours, &mut dice);
        }
        let manifest = manifest.to_string().into();
        let package = Package {
            manifest,
            ..package
        };
        let kept = InstalledExtension::without_files(&package);
        let permissions = RequestedPermissions::from_kept("toy", &kept);
        let _never_panics = permissions
            .as_ref()
            .map(|entry| entry.to_asked(&State::default(), None));
        if package.is_all_known().is_err() {
            continue;
        }
        taken += 1;
        let permissions = permissions.unwrap_or_else(|| panic!("seed {seed}: {}", kept.manifest));
        leads_where_it_says(&kept);
        let whole = kept.clone().with_files_of(&package);
        for api in 1..=API {
            let Some(older) = whole.as_known_to(api) else {
                continue;
            };
            let said = format!("seed {seed}, api {api}: {}", older.manifest);
            assert!(ours_in(&older.manifest).unwrap().api <= api, "{said}");
            assert!(older.package().unwrap().is_all_known().is_ok(), "{said}");
            let again = older.as_known_to(api).map(|its| read(&its.manifest));
            assert_eq!(again, Some(read(&older.manifest)), "{said}");
            assert!(
                RequestedPermissions::from_kept("toy", &older)
                    .unwrap()
                    .is_within(&permissions),
                "{said}"
            );
        }
    }
    assert!(taken > 200, "only {taken} were taken");
}

#[test]
fn an_address_leads_to_the_host_that_somebody_is_shown() {
    let parts = [
        "https://",
        "http://",
        "acme.dev",
        "evil.dev",
        "api.",
        ".",
        "..",
        "/",
        "//",
        "/v1",
        "\\",
        "@",
        ":",
        ":443",
        ":8080",
        "?",
        "#",
        "%2e",
        "%40",
        "[::1]",
        "127.1",
        "0x7f.1",
        "localhost",
        "xn--",
        "\t",
        "\n",
        " ",
        "é.dev",
        "。",
        "ACME.dev",
        "-",
        "_",
    ];
    let mut taken = 0;
    for seed in odd::SEEDS {
        let mut dice = odd::dice(seed);
        let more = (0..seed % 4).map(|_| *parts.choose(&mut dice).unwrap());
        let more: String = more.collect();
        let url = match seed % 3 {
            0 => more,
            1 => format!("https://{more}"),
            _ => format!("https://acme.dev{more}"),
        };
        if let Ok(place) = serde_json::from_value::<Place>(json!({"url": url})) {
            is_where_it_says(place.url(), place.host());
            taken += 1;
        }
    }
    assert!(taken > 50, "only {taken} were taken");
}
