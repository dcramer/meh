use crate::{
    harness::on_device,
    store::{connector_names::Names, server_names::ServerNames},
};
use meh_daemon_common::mcp_servers::{ServerConfig, ServerSource};
use meh_link::{
    icons::sum_of,
    servers::{as_agents_know, reserved_names},
};
use meh_proto::profile::Harness;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const LONGEST_WITH_ITS_SERVER: usize = 64 - "mcp___meh__".len();
const LONGEST_SERVER: usize = 32;
const SHORTEST: usize = 10;
const SUM: usize = 6;
const ADAPTER_SUFFIX: &str = "_meh_";
const AGENT_PREFIX: &str = "mcp_";
const RESERVED_BY_ADAPTED_AGENTS: [&str; 4] = [
    "browser_use",
    "github_copilot_browser",
    "github_mcp_server",
    "workiq",
];

pub fn snake_case(name: &str) -> String {
    let words = name.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    words.join("_")
}

fn assign_snake_case(own_names: &[&str]) -> Vec<String> {
    let mut wanted = BTreeMap::<_, BTreeSet<_>>::new();
    for own in own_names {
        wanted.entry(snake_case(own)).or_default().insert(*own);
    }
    let assign = |own: &&str| {
        let name = snake_case(own);
        let is_free = !name.is_empty() && !own_names.contains(&&*name) && wanted[&name].len() == 1;
        if is_free { name } else { (*own).to_owned() }
    };
    own_names.iter().map(assign).collect()
}

fn is_reserved(name: &str) -> bool {
    let name = format!("{name}_");
    let in_meh = Harness::IN_MEH.into_iter();
    let mut by_agents = in_meh
        .flat_map(|agent| on_device(agent).reserved_server_names())
        .chain(&RESERVED_BY_ADAPTED_AGENTS);
    by_agents.any(|reserved| name.starts_with(&format!("{reserved}_")))
        || name.ends_with(ADAPTER_SUFFIX)
        || name.starts_with(AGENT_PREFIX)
}

fn is_ambiguous(one: &str, other: &str) -> bool {
    let [one, other] = [one, other].map(|name| name.replace('-', "_") + "_");
    one.starts_with(&other) || other.starts_with(&one)
}

fn wanted_server_name(server: &ServerConfig, prefixes: &Names) -> String {
    let identity = server.identity();
    let is_its = |leads: &str| {
        leads == identity
            || matches!(server.source, ServerSource::ExtensionTools { .. })
                && leads.starts_with(&format!("{identity}/"))
    };
    let former = prefixes.iter().find(|(_, leads)| is_its(leads));
    let name = former.map_or_else(|| as_agents_know(&server.name), |(name, _)| name.clone());
    match snake_case(&name) {
        name if name.is_empty() => "connector".to_owned(),
        name if name.len() > LONGEST_SERVER => {
            shorten_with_sum(name, LONGEST_SERVER, &identity).replace("__", "_")
        }
        name => name,
    }
}

pub fn assign_server_names(
    servers: &[ServerConfig],
    prefixes: &Names,
    assigned: &mut ServerNames,
) -> Vec<String> {
    let is_program =
        |server: &&ServerConfig| matches!(server.source, ServerSource::Extension { .. });
    let (programs, others): (Vec<_>, Vec<_>) = servers.iter().partition(is_program);
    let assign = |server: &ServerConfig| {
        let identity = server.identity();
        if let Some((name, _)) = assigned.iter().find(|(_, its)| **its == identity) {
            return name.clone();
        }
        let wanted = wanted_server_name(server, prefixes);
        let joined = wanted.replace('_', "");
        let numbered = (2..).flat_map(|n| [format!("{wanted}{n}"), format!("{joined}{n}")]);
        let is_free = |name: &String| {
            let is_taken = |other: &str| is_ambiguous(name, other);
            let is_known = reserved_names().any(is_taken) || assigned.keys().any(|it| is_taken(it));
            !is_reserved(name) && !is_known
        };
        let mut names = [wanted.clone(), joined.clone()].into_iter().chain(numbered);
        let name = names.find(is_free).expect("there's always another number");
        assigned.insert(name.clone(), identity);
        name
    };
    programs.into_iter().chain(others).map(assign).collect()
}

pub fn assign_tool_names(tools: &[Value]) -> Vec<String> {
    let own_names = tools.iter().map(|tool| tool["name"].as_str());
    let own_names: Vec<_> = own_names.map(Option::unwrap_or_default).collect();
    assign_snake_case(&own_names)
}

fn shorten_tool_name(longest: usize, tool: &Value, assigned: &str) -> String {
    if assigned.len() <= longest {
        return assigned.to_owned();
    }
    let own = tool["name"].as_str().unwrap_or_default();
    shorten_with_sum(snake_case(own), longest, own)
}

pub fn rename_tools(longest: usize, tools: &[Value]) -> Vec<Value> {
    let renamed = tools.iter().zip(assign_tool_names(tools));
    let renamed = renamed.map(|(tool, name)| {
        let name = shorten_tool_name(longest, tool, &name);
        let mut tool = tool.clone();
        tool["name"] = name.into();
        tool
    });
    renamed.collect()
}

pub fn find_tool<'a>(longest: usize, tools: &'a [Value], name: &str) -> Option<&'a Value> {
    tools.iter().find(|tool| tool["name"] == name).or_else(|| {
        let mut renamed = tools.iter().zip(assign_tool_names(tools));
        renamed.find_map(|(tool, its)| {
            let is_named = its == name || shorten_tool_name(longest, tool, &its) == name;
            is_named.then_some(tool)
        })
    })
}

pub fn longest_in(server: &str) -> usize {
    LONGEST_WITH_ITS_SERVER
        .saturating_sub(server.len())
        .max(SHORTEST)
}

pub fn shorten_with_sum(mut start: String, longest: usize, source: &str) -> String {
    start.truncate(longest - SUM - 1);
    let mut sum = sum_of(source.as_bytes());
    sum.truncate(SUM);
    format!("{start}_{sum}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::{Connector, McpServer, ProjectScope};
    use meh_proto::id::ConnectorId;
    use serde_json::json;

    const LONGEST: usize = 39;

    #[test]
    fn a_name_in_snake_case_has_only_letters_digits_and_single_underscores() {
        for (name, given) in [
            ("add-contact-to-segment", "add_contact_to_segment"),
            ("my--linear.app__x_", "my_linear_app_x"),
            ("getIssue", "getIssue"),
        ] {
            assert_eq!(snake_case(name), given);
        }
    }

    #[test]
    fn a_tool_is_found_by_both_of_its_names_and_never_by_anothers() {
        let named = |name: &str| json!({"name": name});
        let own = ["long-press", "list-files", "list.files", "a-b", "a_b"].map(named);
        let given = ["long_press", "list-files", "list.files", "a-b", "a_b"].map(named);
        assert_eq!(rename_tools(LONGEST, &own), given);
        let [mut own_reversed, mut given_reversed] = [own.clone(), given.clone()];
        own_reversed.reverse();
        given_reversed.reverse();
        assert_eq!(rename_tools(LONGEST, &own_reversed), given_reversed);
        for names in [&own, &given] {
            for (tool, name) in own.iter().zip(names) {
                let found = find_tool(LONGEST, &own, name["name"].as_str().unwrap());
                assert_eq!(found, Some(tool), "{name}");
            }
        }
        for unknown in ["long.press", "list_files"] {
            assert_eq!(find_tool(LONGEST, &own, unknown), None);
        }
    }

    #[test]
    fn an_extensions_long_tool_name_is_shortened_and_found_by_each_it_had() {
        const SERVER: &str = "ios_simulator";
        let longest = longest_in(SERVER);
        let fits = "a".repeat(longest);
        let long = "find-everything-there-is-about-a-customer";
        let [longer, colliding] = [format!("{long}-and-more"), long.replace('-', ".")];
        let own = [&*fits, long, &longer].map(|name| json!({"name": name}));
        let given = rename_tools(longest, &own);
        let names: Vec<_> = given
            .iter()
            .map(|it| it["name"].as_str().unwrap())
            .collect();
        assert_eq!(names[0], fits);
        for name in &names[1..] {
            assert!(
                name.starts_with("find_everything_there_is_about_a_"),
                "{name}"
            );
            assert_eq!(format!("mcp__{SERVER}_meh__{name}").len(), 64);
        }
        assert_ne!(names[1], names[2]);

        for (tool, short) in own.iter().zip(&names) {
            let its = tool["name"].as_str().unwrap();
            for name in [its, &snake_case(its), short] {
                assert_eq!(find_tool(longest, &own, name), Some(tool), "{name}");
            }
        }
        let mut reversed = own.to_vec();
        reversed.reverse();
        let mut given_reversed = rename_tools(longest, &reversed);
        given_reversed.reverse();
        assert_eq!(given_reversed, given);

        let own = [long, &colliding, &"長".repeat(longest)].map(|name| json!({"name": name}));
        let given = rename_tools(longest, &own);
        let names: BTreeSet<_> = given
            .iter()
            .map(|it| it["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.len(), own.len(), "{names:?}");
        assert!(names.iter().all(|name| name.len() <= longest), "{names:?}");
    }

    #[test]
    fn an_extension_with_the_longest_name_has_room_for_its_tools() {
        let longest = longest_in(&"a".repeat(LONGEST_SERVER));
        let tool = json!({"name": "find-everything-there-is"});
        let given = rename_tools(longest, std::slice::from_ref(&tool));
        let name = given[0]["name"].as_str().unwrap();
        assert!(
            name.starts_with("find_everythin_") && name.len() == longest,
            "{name}"
        );
    }

    fn connector(id: u64, name: &str) -> ServerConfig {
        let connector = Connector {
            name: name.to_owned(),
            server: McpServer::Command {
                command: "notes".into(),
                args: vec![],
                secrets: vec![],
            },
            used_in: ProjectScope::default(),
        };
        ServerConfig::from_connector(ConnectorId::made_at(id), &connector)
    }

    fn program(name: &str, mark: &str) -> ServerConfig {
        let source = ServerSource::Extension {
            id: name.into(),
            mark: mark.into(),
        };
        ServerConfig {
            source,
            ..connector(0, name)
        }
    }

    fn names_of(servers: &[ServerConfig]) -> Vec<String> {
        assign_server_names(servers, &Names::new(), &mut ServerNames::new())
    }

    #[test]
    fn a_server_is_called_as_its_connector_and_never_starts_anothers_name() {
        let own = [
            "Sentry",
            "Google Drive",
            "my",
            "my-test",
            "sentry",
            "日本語",
        ];
        let servers: Vec<_> = (1..).zip(own).map(|(id, it)| connector(id, it)).collect();
        let given = [
            "sentry",
            "google_drive",
            "my",
            "mytest",
            "sentry2",
            "connector",
        ];
        assert_eq!(names_of(&servers), given);
    }

    #[test]
    fn a_name_an_agent_or_meh_keeps_for_itself_goes_to_nobody() {
        let own = [
            "workspace",
            "Claude AI Notes",
            "notes_meh",
            "meh docs",
            "connectors",
            "codex-apps",
            "mcp",
            "MCP notes",
        ];
        for name in own {
            let given = &names_of(&[connector(1, name)])[0];
            assert!(!is_reserved(given), "{name}: {given}");
            let is_ours = reserved_names().any(|ours| is_ambiguous(given, ours));
            assert!(!is_ours, "{name}: {given}");
        }
    }

    #[test]
    fn the_longest_name_leaves_room_for_tools() {
        let long = "the one with a name that never seems to end ".repeat(2);
        let given = names_of(&[connector(1, &long[..80]), connector(2, &long[..79])]);
        assert_ne!(given[0], given[1]);
        for name in given {
            assert!(
                name.len() <= LONGEST_SERVER && !name.contains("__"),
                "{name}"
            );
            let tool = json!({"name": "find_everything_there_is_about_a_customer"});
            let tools = rename_tools(longest_in(&name), &[tool]);
            let tool = tools[0]["name"].as_str().unwrap();
            assert!(format!("mcp__{name}_meh__{tool}").len() <= 64, "{tool}");
        }
    }

    #[test]
    fn a_name_stays_with_its_server_whatever_comes_and_goes() {
        let mut assigned = ServerNames::new();
        let mut assign =
            |servers: &[ServerConfig]| assign_server_names(servers, &Names::new(), &mut assigned);
        let (first, second) = (connector(1, "browser"), connector(2, "Browser"));
        assert_eq!(assign(std::slice::from_ref(&first)), ["browser"]);
        assert_eq!(assign(std::slice::from_ref(&second)), ["browser2"]);
        let extension = [program("browser", "1")];
        assert_eq!(assign(&extension), ["browser3"]);
        assert_eq!(assign(&[program("browser", "2")]), ["browser3"]);
        assert_eq!(assign(&[second, first]), ["browser2", "browser"]);

        let both = [connector(1, "browser"), program("browser", "1")];
        assert_eq!(names_of(&both), ["browser", "browser2"]);
        let mut assigned = ServerNames::new();
        assign_server_names(&both, &Names::new(), &mut assigned);
        assert_eq!(assigned["browser"], "extension/browser");
    }

    #[test]
    fn a_thread_from_before_keeps_the_names_its_connectors_had() {
        let servers = [connector(1, "Tracker"), connector(2, "Tracker")];
        let prefixes = Names::from([
            ("tracker".to_owned(), servers[1].leads()),
            ("my-tracker".to_owned(), servers[0].leads()),
        ]);
        let given = assign_server_names(&servers, &prefixes, &mut ServerNames::new());
        assert_eq!(given, ["my_tracker", "tracker"]);
    }
}
