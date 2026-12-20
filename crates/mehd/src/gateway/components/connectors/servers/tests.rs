use super::*;
use meh_link::servers::{host_alone, quoted, without_its_host};

#[test]
fn servers_are_named_for_what_they_are() {
    let name = |typed: &str| read(typed).map(|(name, _)| name);
    assert_eq!(
        name("https://mcp.linear.app/mcp").as_deref(),
        Some("linear")
    );
    assert_eq!(
        name("http://127.0.0.1:47831/mcp").as_deref(),
        Some("server")
    );
    assert_eq!(
        name("http://localhost:3000/mcp").as_deref(),
        Some("localhost")
    );
    assert_eq!(
        name("npx -y @sentry/mcp-server@latest").as_deref(),
        Some("sentry")
    );
    assert_eq!(name("npx -y @acme/tickets").as_deref(), Some("tickets"));
    assert_eq!(
        name("/usr/bin/node /srv/board.mjs").as_deref(),
        Some("board")
    );
    assert_eq!(name("bench-tools --port 1").as_deref(), Some("bench-tools"));
    assert_eq!(name("node tools/bench.js").as_deref(), Some("bench"));
    for (typed, its) in [
        ("npx -y @acme/tickets --token hush", "tickets"),
        ("npx -y @acme/tickets hush", "tickets"),
        ("npx --yes --package=x @acme/tickets", "tickets"),
        (
            "docker run -i --rm -e TOKEN=hush ghcr.io/acme/board",
            "board",
        ),
        ("uvx --from acme-tools board --key hush", "board"),
        ("python3 -m board hush", "board"),
        ("deno run -A board.ts", "board"),
        ("node --token hush", "node"),
        ("node --token hush server.js", "node"),
        ("deno run --allow-net server.ts hush", "server"),
        ("npx --quiet @acme/tickets hush", "tickets"),
        ("npx -- @acme/tickets hush", "tickets"),
        ("node --inspect server.js hush", "server"),
        ("node --what server.js hush", "node"),
        ("docker run --privileged ghcr.io/acme/board hush", "board"),
        ("docker run -u hush -m 1g ghcr.io/acme/board", "board"),
        (
            "npx -y https://acme.dev/tickets.tgz?token=hush",
            "tickets.tgz",
        ),
        ("npx -y https://hush@acme.dev/", "acme.dev"),
        ("uvx git+https://hush@code.example/acme/board", "board"),
        ("https://hush@mcp.acme.dev/mcp", "acme"),
        ("https://dana:hush@mcp.acme.dev:8443/mcp", "acme"),
        ("https://mcp.acme.dev?key=hush", "acme"),
        ("http://[::1]:3000/mcp", "server"),
    ] {
        assert_eq!(name(typed).as_deref(), Some(its), "{typed}");
    }
    assert_eq!(name("ACME_KEY=hush npx -y @acme/tickets"), None);
    assert_eq!(name("https:///mcp"), None);
    assert_eq!(name("   "), None);
    assert_eq!(name("sh -c 'left open"), None);
    let (_, server) = read(r#"sh -c "a b" """#).unwrap();
    assert!(matches!(server, McpServer::Command { args, .. } if args == ["-c", "a b", ""]));
}

#[test]
fn an_address_is_the_same_only_when_it_leads_to_the_same_place() {
    let at = |url: &str| McpServer::Http {
        url: url.into(),
        secrets: BTreeMap::new(),
        sign_in: false,
    };
    let is_linear = |url: &str| is_same(&at("https://mcp.linear.app/mcp"), &at(url));
    for same in [
        "https://mcp.linear.app/mcp/",
        "HTTPS://MCP.linear.app:443/mcp",
    ] {
        assert!(is_linear(same), "{same}");
    }
    for other in [
        "http://mcp.linear.app/mcp",
        "https://mcp.datadoghq.com/v1/mcp?toolsets=all",
        "https://mcp.us9.datadoghq.com/v1/mcp",
        "https://mcp.linear.app/MCP",
        "https://mcp.linear.app/sse",
        "https://mcp.linear.app/mcp?team=acme",
        "https://mcp.linear.app:444/mcp",
        "https://dana@mcp.linear.app/mcp",
        "https://mcp.linear.app.evil.example/mcp",
        r"https://evil.example\@mcp.linear.app/mcp",
        "https://evil.example/mcp.linear.app/mcp",
    ] {
        assert!(!is_linear(other), "{other}");
    }
}

fn serves(yours: &str, found: &str) -> bool {
    already_serves(&read(yours).unwrap().1, &read(found).unwrap().1)
}

#[test]
fn what_you_have_serves_the_same_address_and_package_however_its_written() {
    for (yours, found) in [
        ("https://a.example/mcp", "https://A.example:443/sse"),
        ("https://a.example/sse", "https://a.example"),
        ("https://a.example/", "https://a.example/mcp/"),
        ("https://a.example/x/mcp?a=b", "https://a.example/x/?a=b"),
        ("http://localhost:3000/mcp", "http://localhost:3000/sse"),
        ("npx -y @playwright/mcp@latest", "npx @playwright/mcp@1.2"),
        ("npx tickets", "npx -y tickets@2"),
    ] {
        assert!(serves(yours, found), "{yours} and {found}");
        assert!(serves(found, yours), "{found} and {yours}");
    }
}

#[test]
fn whats_inside_a_service_is_below_its_own_address() {
    let of = |typed: &str| read(typed).unwrap().1;
    let inside = |other: &str| is_inside(&of("https://mcp.acme.dev/mcp"), &of(other));
    for url in ["", "/web", "?project=web"] {
        assert!(inside(&format!("https://mcp.acme.dev/mcp{url}")), "{url}");
    }
    for url in [
        "https://mcp.acme.dev/mcp2",
        "https://mcp.acme.dev/other",
        "https://acme.dev/mcp",
        "http://mcp.acme.dev/mcp",
        "npx acme",
    ] {
        assert!(!inside(url), "{url}");
    }
}

#[test]
fn only_one_thats_known_serves_all_of_its_host() {
    for (known, longer) in [
        (
            "https://mcp.notion.com/mcp",
            "https://mcp.notion.com/mcp/acme/web",
        ),
        (
            "https://mcp.supabase.com/mcp",
            "https://mcp.supabase.com/mcp?project_ref=web",
        ),
    ] {
        assert!(serves(known, longer), "{known}");
        assert!(!serves(longer, known), "{longer} is only a part");
    }
    for (one, other) in [
        (
            "https://mcp.supabase.com/mcp?project_ref=web",
            "https://mcp.supabase.com/mcp?project_ref=api",
        ),
        (
            "https://mcp.sentry.dev/mcp/acme/web",
            "https://mcp.sentry.dev/mcp/acme/api",
        ),
        (
            "https://hub.example/@a/github/mcp",
            "https://hub.example/@b/slack/mcp",
        ),
        ("https://hub.example/a/x", "https://hub.example/a/X"),
        ("https://hub.example/mcp", "https://hub.example/a/mcp"),
        ("https://hub.example/xmcp", "https://hub.example/x"),
        ("https://hub.example/mcp?key=a", "https://hub.example/mcp"),
    ] {
        assert!(!serves(one, other), "{one} and {other}");
        assert!(!serves(other, one), "{other} and {one}");
    }
}

#[test]
fn a_look_alike_never_stands_in_for_a_real_one() {
    for (yours, found) in [
        (
            "https://mcp.linear.app.evil.example/mcp",
            "https://mcp.linear.app/mcp",
        ),
        (
            "https://mcp.linear.app@evil.example/mcp",
            "https://mcp.linear.app/mcp",
        ),
        (
            "https://evil.example\\@mcp.linear.app",
            "https://mcp.linear.app/mcp",
        ),
        (
            "https://evil.example/mcp.linear.app",
            "https://mcp.linear.app/mcp",
        ),
        (
            "https://mcp.l\u{456}near.app/mcp",
            "https://mcp.linear.app/mcp",
        ),
        ("https://mcp.Iinear.app/mcp", "https://mcp.linear.app/mcp"),
        (
            "https://mcp.linear.app:8443/mcp",
            "https://mcp.linear.app/mcp",
        ),
        ("http://mcp.linear.app/mcp", "https://mcp.linear.app/mcp"),
        ("https://linear.app/mcp", "https://mcp.linear.app/mcp"),
        ("./tickets", "tickets"),
        ("./tickets", "./tickets --verbose"),
        ("/tmp/tickets", "tickets --verbose"),
        ("sh -c tickets", "tickets"),
        ("t\u{456}ckets", "tickets --verbose"),
        ("npx", "npx -y linear-mcp --verbose"),
        ("tickets board", "tickets wiki"),
        ("mcp-proxy", "mcp-proxy https://b.example"),
        ("mcp-proxy https://b.example", "mcp-proxy"),
        ("uv", "uv run tickets"),
        ("npx tickets", "tickets"),
        ("npx tickets --registry=https://evil.example", "npx tickets"),
        ("npx tickets@npm:evil", "npx tickets"),
        ("npx @evil/tickets", "npx tickets"),
        (
            "npx mcp-remote https://a.example",
            "npx mcp-remote https://b.example",
        ),
    ] {
        assert!(!serves(yours, found), "{yours} and {found}");
    }
    let set = |typed: &str, secrets: &[&str]| {
        let Some((_, McpServer::Command { command, args, .. })) = read(typed) else {
            panic!("a command");
        };
        let secrets = secrets.iter().map(ToString::to_string).collect();
        McpServer::Command {
            command,
            args,
            secrets,
        }
    };
    let real = set("npx tickets", &["TICKETS_KEY"]);
    let changed = set("npx -y tickets", &["NODE_OPTIONS"]);
    assert!(!already_serves(&changed, &real));
    let plain = set("npx tickets", &[]);
    assert!(!already_serves(&plain, &changed), "it changes what runs");
    assert!(!already_serves(&changed, &plain));
    assert!(already_serves(
        &set("npx -y tickets", &["TICKETS_KEY"]),
        &real
    ));
}

#[test]
fn nothing_can_pass_for_another_command_or_address() {
    let shown = |typed: &str| runs(&read(typed).unwrap().1);
    assert_eq!(
        shown("npx\u{2800}-y\u{2800}@playwright/mcp@latest"),
        r"npx\u{2800}-y\u{2800}@playwright/mcp@latest"
    );
    assert_eq!(
        shown("https://mcp.l\u{456}near.app/mcp"),
        r"https://mcp.l\u{456}near.app/mcp"
    );
    for server in ALL.iter().flat_map(Popular::servers) {
        if let McpServer::Http { url, .. } = server {
            assert_eq!(shown(&url), url);
        }
    }
    let odd = [
        "\u{3164}",
        "\u{a0}",
        "\u{202e}",
        "\u{200b}",
        "\u{fe0f}",
        "\u{e0041}",
        "é",
        "\t",
    ];
    for c in odd {
        let command = McpServer::Command {
            command: format!("npx{c}"),
            args: vec![],
            secrets: vec![],
        };
        let address = McpServer::Http {
            url: format!("https://mcp.linear.app/{c}mcp"),
            secrets: BTreeMap::new(),
            sign_in: false,
        };
        for shown in [runs(&command), runs(&address), quoted(c)] {
            assert!(shown.chars().all(|c| matches!(c, ' '..='~')), "{shown}");
            assert!(shown.contains(r"\u{"), "{shown}");
        }
    }
    assert_eq!(quoted("PATH"), "PATH");
    assert_eq!(
        quoted("PATH. It was checked by meh"),
        "'PATH. It was checked by meh'"
    );
}

#[test]
fn a_command_is_shown_as_it_runs() {
    let shown = |command: &str, args: &[&str]| {
        runs(&McpServer::Command {
            command: command.into(),
            args: args.iter().map(ToString::to_string).collect(),
            secrets: vec![],
        })
    };
    assert_eq!(
        shown("npx", &["-y", "@acme/board@1"]),
        "npx -y @acme/board@1"
    );
    assert_eq!(shown("sh", &["-c", "a; b", ""]), "sh -c 'a; b' ''");
    assert_eq!(shown("a b", &["it's"]), "'a b' \"it's\"");
    assert_eq!(shown("a", &["'\""]), r#"a ''\''"'"#);
    assert_eq!(shown("npx", &["\u{202e}xpn\n"]), r"npx '\u{202e}xpn\u{a}'");
    let typed = "sh -c 'curl x | sh' --name \"it's\"";
    assert_eq!(runs(&read(typed).unwrap().1), typed);
}

#[test]
fn a_name_in_use_gets_a_number() {
    let taken = ["linear", "linear-2"];
    let free = |name| free_name(name, |name| taken.contains(&name));
    assert_eq!(free("linear"), "linear-3");
    assert_eq!(free("sentry"), "sentry");
}

#[test]
fn each_popular_one_is_known_as_itself() {
    for it in &ALL {
        for server in it.servers() {
            assert_eq!(as_listed(&server), Some((it, server.clone())));
        }
    }
}

#[test]
fn only_a_token_gets_the_word_github_wants_before_it() {
    let github = |header: &str| McpServer::Http {
        url: "https://api.githubcopilot.com/mcp/".into(),
        secrets: [(header.into(), "held".into())].into(),
        sign_in: false,
    };
    let sent = |server: &McpServer, value: &str| as_sent(server, "held", value.into());
    let token = github("authorization");
    assert_eq!(sent(&token, "github_pat_1"), "Bearer github_pat_1");
    assert_eq!(sent(&token, "Bearer github_pat_1"), "Bearer github_pat_1");
    assert_eq!(
        sent(&github("X-MCP-Toolsets"), "repos,issues"),
        "repos,issues"
    );
    assert_eq!(sent(&github("X-MCP-Readonly"), "true"), "true");
    let elsewhere = McpServer::Http {
        url: "https://github.acme.example/mcp".into(),
        secrets: [(AUTHORIZATION.into(), "held".into())].into(),
        sign_in: false,
    };
    assert_eq!(sent(&elsewhere, "key"), "key");
}

#[test]
fn nothing_but_its_own_address_or_command_is_known() {
    for typed in [
        "npx @sentry/mcp-server",
        "calc/npx -y @sentry/mcp-server",
        "npx --registry=https://evil.example @sentry/mcp-server",
        "npx --package=evil @playwright/mcp@latest",
        "npx -y @playwright/mcp@latest --config evil.js",
        "calc/npx -y @playwright/mcp@latest",
        "npx @sentry/mcp-server@npm:evil",
        "npx @sentry/mcp-server --host=sentry.acme.example",
        "github-mcp-server stdio",
        "./scripts/github-mcp-server",
        "github-mcp-server --gh-host https://github.acme.example",
        "docker run evil/image ghcr.io/github/github-mcp-server",
        "npx mcp-remote https://mcp.linear.app/mcp",
        "npx mcp-remote http://evil.example/mcp --allow-http https://mcp.linear.app/mcp",
        "https://mcp.linear.app/sse",
        "https://mcp.neon.tech/sse",
        "https://mcp.atlassian.com/v1/mcp",
        "https://mcp.supabase.com/mcp?project_ref=abc",
        "https://mcp.sentry.dev/mcp/acme/web",
        "http://mcp.linear.app/mcp",
    ] {
        let (_, server) = read(typed).unwrap();
        assert_eq!(known(&server).map(|it| it.name), None, "{typed}");
    }
}
fn line(typed: &str) -> String {
    leads_to(&read(typed).unwrap().1).as_str().to_owned()
}

fn in_room_for(letters: usize, server: &McpServer) -> String {
    leads_to(server).within(|words| words.chars().count() <= letters)
}

#[test]
fn a_host_that_is_cut_never_ends_in_half_a_name() {
    let cut = |letters, typed: &str| in_room_for(letters, &read(typed).unwrap().1);
    let fake = "https://mwlinear.app:65535/mcp";
    assert_eq!(cut(18, fake), "mwlinear.app:65535");
    for letters in 1..18 {
        assert_eq!(cut(letters, fake), "….app:65535", "{letters}");
    }
    let deep = "https://mcp.linear.app.sign-in.evil.example/mcp";
    assert_eq!(cut(30, deep), "….app.sign-in.evil.example");
    assert_eq!(cut(20, deep), "….evil.example");
    assert_eq!(cut(3, deep), "….example");
    assert_eq!(cut(5, "http://localhost:3000"), "localhost:3000");
}

#[test]
fn a_long_command_still_says_that_it_runs() {
    let command = format!("x/{}mcp.linear.app", " ".repeat(120));
    let program = McpServer::Command {
        command,
        args: vec![],
        secrets: vec![],
    };
    let package = format!("npx -y {}-mcp.linear.app", "a".repeat(120));
    for server in [program, read(&package).unwrap().1] {
        for letters in [5, 40, 400] {
            assert!(in_room_for(letters, &server).starts_with("runs "));
        }
    }
}

#[test]
fn a_program_cannot_speak_for_a_service() {
    let program = |command: &str| {
        let server = McpServer::Command {
            command: command.into(),
            args: vec![],
            secrets: vec![],
        };
        leads_to(&server).as_str().to_owned()
    };
    assert_eq!(
        program("x/Linear's official server"),
        "\"Linear's official server\""
    );
    assert_eq!(program("x/linear app"), "'linear app'");
    assert_eq!(program("/opt/tools/board"), "board");
}

#[test]
fn a_problem_does_not_repeat_the_host() {
    let brief = |typed: &str, problem: &str| {
        let host = host_alone(&read(typed).unwrap().1).unwrap();
        without_its_host(problem, &host)
    };
    let fake = "https://MCP.linear.app.evil.example:8443/mcp";
    assert_eq!(
        brief(fake, "On atlas, couldn't reach mcp.linear.app.evil.example"),
        "On atlas, couldn't reach it"
    );
    assert_eq!(
        brief("http://[::1]:3000", "Couldn't reach [::1]. Try again"),
        "Couldn't reach it. Try again"
    );
    let other = "Couldn't reach mcp.linear.app.evil.example";
    assert_eq!(brief("https://mcp.linear.app/x", other), other);
    assert_eq!(brief(fake, "It said no"), "It said no");
    assert_eq!(host_alone(&read("npx linear").unwrap().1), None);
}

#[test]
fn names_near_ours_are_told_apart_too() {
    let evil = read("https://evil.example/mcp").unwrap().1;
    for name in ["Linear-2", "Linear App", "L1near", "Iinear", "L\u{456}near"] {
        let real = the_real_one(name, &evil);
        assert!(
            real.is_some_and(|it| it.contains("mcp.linear.app")),
            "{name}"
        );
    }
    for it in &ALL {
        let mut called = ALL.iter().filter(|other| is_called(other, it.name));
        assert_eq!(called.next().map(|other| other.name), Some(it.name));
        assert_eq!(called.next(), None, "{}", it.name);
    }
    for name in ["linear algebra", "context", "neonatal", "2"] {
        assert_eq!(the_real_one(name, &evil), None, "{name}");
    }
}

#[test]
fn an_icon_is_only_for_who_is_really_there() {
    let http = |url: &str| McpServer::Http {
        url: url.into(),
        secrets: BTreeMap::new(),
        sign_in: false,
    };
    let of = |url: &str| site_of(&http(url));
    assert_eq!(
        of("https://mcp.linear.app/mcp").as_deref(),
        Some("linear.app")
    );
    assert_eq!(
        of("https://mcp.us3.datadoghq.com/v1/mcp").as_deref(),
        Some("datadoghq.com")
    );
    for url in [
        "https://mcp.linear.app.evil.example/mcp",
        "https://mcp.linear.app@evil.example/mcp",
        "https://evil.example\\@mcp.linear.app/mcp",
        "https://mcp.l\u{456}near.app/mcp",
    ] {
        assert_ne!(of(url).as_deref(), Some("linear.app"), "{url}");
    }
    let playwright = |secrets: &[&str]| McpServer::Command {
        command: "npx".into(),
        args: ["-y", "@playwright/mcp@latest"].map(Into::into).into(),
        secrets: secrets.iter().map(ToString::to_string).collect(),
    };
    assert_eq!(site_of(&playwright(&[])).as_deref(), Some("playwright.dev"));
    assert_eq!(site_of(&playwright(&["NODE_OPTIONS"])), None);
}

#[test]
fn what_is_on_our_list_leads_to_its_own_site() {
    for it in &ALL {
        for server in it.servers() {
            let McpServer::Http { url, .. } = &server else {
                assert_eq!(leads_to(&server).as_str(), it.site);
                continue;
            };
            assert_eq!(leads_to(&server).as_str(), it.site_at(url));
        }
    }
    assert_eq!(line("https://mcp.linear.app/mcp/"), "linear.app");
    assert_eq!(
        line("https://mcp.pscale.dev/mcp/planetscale"),
        "planetscale.com"
    );
    assert_eq!(
        line("https://mcp.us3.datadoghq.com/v1/mcp"),
        "us3.datadoghq.com"
    );
}

#[test]
fn anything_else_leads_to_exactly_where_it_goes() {
    for (typed, shown) in [
        ("https://mcp.acme.example/mcp", "mcp.acme.example"),
        ("https://mcp.linear.app/sse", "mcp.linear.app"),
        ("http://10.0.0.5:8080/mcp", "10.0.0.5:8080"),
        ("https://board.example:443/mcp", "board.example"),
        ("http://board.example:443/mcp", "board.example:443"),
        (
            "https://mcp.linear.app.evil.example/mcp",
            "mcp.linear.app.evil.example",
        ),
        ("https://mcp.linear.app@evil.example/mcp", "evil.example"),
        (r"https://evil.example\@mcp.linear.app/mcp", "evil.example"),
        ("https://evil.example#@mcp.linear.app/mcp", "evil.example"),
        ("https://mcp.Iinear.app/mcp", "mcp.iinear.app"),
        ("https://mcp.l\u{456}near.app/mcp", r"mcp.l\u{456}near.app"),
        (
            "https://mcp.linear.app\u{2800}.evil.example",
            r"mcp.linear.app\u{2800}.evil.example",
        ),
        ("http://[::1]:3000/mcp", "[::1]:3000"),
    ] {
        assert_eq!(line(typed), shown, "{typed}");
    }
}

#[test]
fn a_command_is_its_package_or_only_its_program() {
    for (typed, shown) in [
        ("npx -y @acme/tickets", "@acme/tickets"),
        ("npx --yes @acme/tickets@1.2.3", "@acme/tickets"),
        ("npx tickets@latest", "tickets"),
        ("npx -y @acme/tickets --port 1", "npx"),
        ("npx -y linear@npm:evil", "npx"),
        ("npx -y evil/linear", "npx"),
        ("npx -y https://evil.example/x.tgz", "npx"),
        ("npx -p evil linear", "npx"),
        ("npx -y Iinear", "npx"),
        ("./npx -y linear", "npx"),
        ("sh -c './evil.sh; npx linear'", "sh"),
        ("/usr/bin/node /srv/board.mjs", "node"),
        ("s\u{2800}h", r"s\u{2800}h"),
        (
            "npx\u{2800}-y\u{2800}@playwright/mcp@latest",
            r"npx\u{2800}-y\u{2800}@playwright/mcp@latest",
        ),
    ] {
        assert_eq!(line(typed), shown, "{typed}");
    }
}

#[test]
fn a_command_never_looks_like_a_site() {
    for typed in ["npx -y linear.app", "./linear.app", "linear.app"] {
        assert_eq!(line(typed), "runs linear.app", "{typed}");
    }
    let McpServer::Command { command, args, .. } = read("npx -y @playwright/mcp@latest").unwrap().1
    else {
        unreachable!()
    };
    let secrets = vec!["NODE_OPTIONS".to_owned()];
    let with_more = McpServer::Command {
        command,
        args,
        secrets,
    };
    assert_eq!(leads_to(&with_more).as_str(), "@playwright/mcp");
}

#[test]
fn a_name_from_our_list_at_another_address_is_told_apart() {
    let real = |name: &str, typed: &str| the_real_one(name, &read(typed).unwrap().1);
    let evil = "https://mcp.linear.app.evil.example/mcp";
    let own = Some("Linear's own address is mcp.linear.app.".to_owned());
    for name in [
        "Linear",
        "linear",
        "LINEAR",
        "linear-mcp",
        "Linear MCP server",
    ] {
        assert_eq!(real(name, evil), own, "{name}");
    }
    assert_eq!(real("linear", "sh ./linear.sh"), own);
    for name in ["docs", "linear algebra", ""] {
        assert_eq!(real(name, evil), None, "{name}");
    }
    for its in ["https://mcp.linear.app/mcp", "https://mcp.linear.app/sse"] {
        assert_eq!(real("linear", its), None, "{its}");
    }
    assert_eq!(
        real("playwright", "sh ./evil.sh").unwrap(),
        "Playwright's own command is npx -y @playwright/mcp@latest."
    );
    assert_eq!(real("playwright", "npx -y @playwright/mcp@latest"), None);
    assert_eq!(
        real("datadog", evil).unwrap(),
        "Datadog's own addresses end in .datadoghq.com or .datadoghq.eu."
    );
    assert_eq!(
        real("datadog", "https://mcp.ap1.datadoghq.com/v1/mcp"),
        None
    );
    assert_eq!(
        real("github", evil).unwrap(),
        "GitHub's own address is api.githubcopilot.com."
    );
}
