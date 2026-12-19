use super::*;
use std::collections::BTreeSet;

fn named(name: &str) -> &'static Popular {
    ALL.iter().find(|it| it.name == name).unwrap()
}

#[test]
fn each_is_there_once_and_encrypted() {
    let once = |all: Vec<String>| all.iter().collect::<BTreeSet<_>>().len() == all.len();
    assert!(once(ALL.iter().map(|it| it.name.to_lowercase()).collect()));
    let addresses = ALL.iter().flat_map(Popular::addresses);
    assert!(once(addresses.map(str::to_owned).collect()));
    for it in &ALL {
        for url in it.addresses() {
            assert!(url.starts_with("https://"), "{url}");
        }
        assert!(!it.servers().is_empty());
        for server in it.servers() {
            let signs_in = matches!(server, McpServer::Http { sign_in: true, .. });
            assert_eq!(signs_in, it.needs == Needs::SignIn);
        }
    }
}

#[test]
fn a_host_belongs_to_a_service_only_inside_its_own_sites() {
    for it in &ALL {
        let own = it.sites().iter().map(|site| site.of);
        for host in own.chain([it.site]).chain(it.hosts()) {
            assert_eq!(whose(host), Some(it), "{host}");
        }
        assert_eq!(whose(&format!("static.{}", it.site)), Some(it));
        assert_eq!(whose(&format!("{}.", it.site)), Some(it));
        assert_eq!(whose(&format!("fake{}", it.site)), None);
        assert_eq!(whose(&format!("{}.evil.example", it.site)), None);
    }
}

#[test]
fn each_says_what_it_is_for_in_a_few_words() {
    for it in &ALL {
        assert!(it.about.len() <= 40, "{}", it.about);
        assert!(!it.about.ends_with('.') && !it.about.contains("http"));
        let is_a_command = matches!(it.reach, Reach::Command(_));
        assert_eq!(it.needs == Needs::Node, is_a_command);
    }
}

#[test]
fn each_has_a_site_of_its_own_that_is_only_a_host() {
    let sites: BTreeSet<_> = ALL.iter().map(|it| it.site).collect();
    assert_eq!(sites.len(), ALL.len());
    for site in sites {
        let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.';
        assert!(site.contains('.') && site.chars().all(is_plain), "{site}");
        assert!(!site.starts_with("mcp.") && !site.starts_with("www."));
    }
    let (planetscale, datadog) = (named("PlanetScale"), named("Datadog"));
    assert_eq!(
        planetscale.site_at(planetscale.addresses()[0]),
        "planetscale.com"
    );
    assert_eq!(datadog.site_at(datadog.addresses()[1]), "us3.datadoghq.com");
}

#[test]
fn a_host_leads_to_the_one_there_and_a_command_has_none() {
    for it in &ALL {
        assert_eq!(it.hosts().is_empty(), it.needs == Needs::Node);
        assert_eq!(it.hosts().len(), it.addresses().len());
        for host in it.hosts() {
            assert_eq!(at(host), Some(it), "{host}");
        }
    }
    for host in ["", "npx", "notion.com", "mcp.notion.com.evil.example"] {
        assert_eq!(at(host), None, "{host}");
    }
    assert_eq!(host_of("https://mcp.linear.app@evil.example/mcp"), None);
}

#[test]
fn each_site_of_datadog_is_datadog() {
    let sites = named("Datadog").sites();
    let names: Vec<_> = sites.iter().map(|site| site.name).collect();
    assert_eq!(names, ["US1", "US3", "US5", "EU1", "AP1", "AP2", "UK1"]);
    for site in sites {
        assert_eq!(site.url, format!("https://mcp.{}/v1/mcp", site.of));
    }
    assert!(named("Sentry").sites().is_empty());
}

fn site_at(url: &str) -> Option<String> {
    site_of(&McpServer::Http {
        url: url.into(),
        secrets: BTreeMap::new(),
        sign_in: false,
    })
}

#[test]
fn each_popular_one_leads_to_its_own_site() {
    for it in &ALL {
        for server in it.servers() {
            assert_eq!(site_behind(&server).as_deref(), Some(it.site));
            let is_asked = popular_sites().any(|site| site == it.site);
            assert_eq!(site_of(&server).is_some(), is_asked, "{}", it.name);
        }
    }
    let linear = site_at("https://MCP.linear.app/mcp/readonly");
    assert_eq!(linear.as_deref(), Some("linear.app"));
}

#[test]
fn githubs_is_never_asked_for_since_we_draw_it() {
    assert_eq!(popular_sites().count(), ALL.len() - 1);
    for url in [
        "https://API.githubcopilot.com/mcp/readonly",
        "https://github.com/mcp",
    ] {
        assert_eq!(site_at(url), None, "{url}");
    }
}

#[test]
fn any_other_one_only_leads_to_the_host_it_really_has() {
    for (url, site) in [
        ("https://MCP.Acme.dev/mcp", Some("mcp.acme.dev")),
        ("https://mcp.acme.dev:8443/mcp", Some("mcp.acme.dev")),
        ("https://mcp.acme.dev./mcp", Some("mcp.acme.dev")),
        ("https://linear.app@evil.example/mcp", Some("evil.example")),
        (
            "https://mcp.linear.app.evil.example/",
            Some("mcp.linear.app.evil.example"),
        ),
        ("https://bücher.example/", Some("xn--bcher-kva.example")),
        ("http://mcp.acme.dev/mcp", None),
        ("https://10.0.0.5:8080/mcp", None),
        ("https://2130706433/mcp", None),
        ("https://0x7f.1/mcp", None),
        ("https://[::1]/mcp", None),
        ("https://localhost:3000/mcp", None),
        ("https://nas/mcp", None),
        ("nonsense", None),
    ] {
        assert_eq!(site_at(url).as_deref(), site, "{url}");
    }
}

#[test]
fn a_command_has_a_site_only_when_it_is_a_popular_one() {
    let command = |args: &[&str]| {
        site_of(&McpServer::Command {
            command: "npx".into(),
            args: args.iter().map(ToString::to_string).collect(),
            secrets: vec!["TOKEN".into()],
        })
    };
    let playwright = command(&["-y", "@playwright/mcp@latest"]);
    assert_eq!(playwright.as_deref(), Some("playwright.dev"));
    assert_eq!(command(&["-y", "@evil/playwright@latest"]), None);
}
