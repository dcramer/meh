use crate::store::connector_names::Names;
use meh_link::{
    icons::sum_of,
    servers::{MEH, as_agents_know, plain_name, reserved_names},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    iter::once,
};

const LONGEST_WITH_ITS_SERVER: usize = 64 - "mcp___meh__".len();
const LONGEST_CONNECTOR: usize = 20;
const SUM: usize = 6;
const OF_MEHS_TOOLS: &str = "skill";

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

pub fn assign_prefix(connector: &str, leads: &str, assigned: &mut Names) -> String {
    let former = as_agents_know(connector);
    let mut formers = once(former.clone())
        .chain((2..).map(|n| format!("{former}-{n}")))
        .map_while(|name| assigned.get_key_value(&name));
    if let Some((name, _)) = formers.find(|(_, its)| *its == leads) {
        return name.clone();
    }
    let own = match snake_case(&former) {
        own if own.is_empty() => "connector".to_owned(),
        own => own,
    };
    let joined = own.replace('_', "");
    let others = (2..).flat_map(|n| [format!("{own}{n}"), format!("{joined}{n}")]);
    let start_of = |name: &str| name.replace('-', "_") + "_";
    let is_free = |name: &String| {
        let start = start_of(name);
        let mut others = assigned.iter().filter(|(_, its)| *its != leads);
        !others.any(|(other, _)| {
            let other = start_of(other);
            start.starts_with(&other) || other.starts_with(&start)
        })
    };
    let mut names = once(own.clone()).chain(others);
    let name = names.find(is_free).expect("there's always another number");
    assigned.insert(name.clone(), leads.to_owned());
    name
}

pub fn extension_server_name(own: &str) -> String {
    let name = own.replace('-', "_");
    let is_ours = name.ends_with("_meh") || reserved_names().any(|ours| ours == name);
    let keeps_its_own = is_ours || name.contains("__");
    if keeps_its_own { own.to_owned() } else { name }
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
    LONGEST_WITH_ITS_SERVER - server.len()
}

pub fn are_ours_kept(began_with: &Names) -> bool {
    began_with.get(OF_MEHS_TOOLS).is_none_or(|it| it == MEH)
}

pub fn scheme(connector: &str) -> String {
    let name = as_agents_know(connector).replace('_', "-");
    match name.starts_with(|first: char| first.is_ascii_alphabetic()) {
        true => name,
        false => format!("c{name}"),
    }
}

pub fn in_one_server(
    longest: usize,
    prefix: &str,
    leads: &str,
    name: &str,
    taken: &mut BTreeSet<String>,
) -> String {
    let plain = plain_name(name);
    let whole = format!("{prefix}_{plain}");
    if whole.len() <= longest && taken.insert(whole.clone()) {
        return whole;
    }
    let start = match whole.len() <= longest {
        true => whole,
        false => format!("{:.LONGEST_CONNECTOR$}_{plain}", prefix),
    };
    let short = shorten_with_sum(start, longest, &format!("{leads}/{name}"));
    taken.insert(short.clone());
    short
}

fn shorten_with_sum(mut start: String, longest: usize, source: &str) -> String {
    start.truncate(longest - SUM - 1);
    let mut sum = sum_of(source.as_bytes());
    sum.truncate(SUM);
    format!("{start}_{sum}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::servers::{CONNECTORS, CONNECTORS_BEFORE};
    use serde_json::json;

    const LONGEST: usize = 39;

    #[test]
    fn a_tools_name_starts_with_its_connectors_and_fits_every_agent() {
        let mut taken = BTreeSet::new();
        let mut name = |connector: &str, name: &str| {
            in_one_server(
                LONGEST,
                &as_agents_know(connector),
                &format!("connector/{connector}"),
                name,
                &mut taken,
            )
        };
        assert_eq!(name("Sentry", "search_issues"), "sentry_search_issues");
        assert_eq!(
            name("Google Drive", "files.list"),
            "google-drive_files-list"
        );
        let long = "find_everything_there_is_about_a_customer_and_more";
        let shortened = name("Sentry", long);
        assert_eq!(shortened.len(), LONGEST);
        assert!(
            shortened.starts_with("sentry_find_everything_there_is_"),
            "{shortened}"
        );
        assert_ne!(shortened, name("Sentry", &format!("{long}_again")));
        let all_of_it = name("The one with a name that never seems to end at all", "find");
        assert!(
            all_of_it.contains("_find_") && all_of_it.len() <= LONGEST,
            "{all_of_it}"
        );
    }

    #[test]
    fn a_whole_name_fits_and_what_a_running_agent_knows_stays_as_it_was() {
        assert_eq!(longest_in(CONNECTORS), LONGEST);
        assert_eq!(longest_in(CONNECTORS_BEFORE), 43);
        let whole = format!("mcp__{CONNECTORS}_meh__{}", "a".repeat(LONGEST));
        assert_eq!(whole.len(), 64);
    }

    #[test]
    fn two_tools_never_get_one_name() {
        let mut taken = BTreeSet::new();
        let mut name = |connector: &str, name: &str| {
            in_one_server(
                LONGEST,
                &as_agents_know(connector),
                connector,
                name,
                &mut taken,
            )
        };
        let all = [
            name("a", "b_c"),
            name("a_b", "c"),
            name("A", "b.c"),
            name("a", "b-c"),
        ];
        assert_eq!(all[0], "a_b_c");
        assert_eq!(BTreeSet::from(all.clone()).len(), 4, "{all:?}");
    }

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
        let longest = longest_in(&"a".repeat(40));
        let tool = json!({"name": "find-everything"});
        let given = rename_tools(longest, std::slice::from_ref(&tool));
        let name = given[0]["name"].as_str().unwrap();
        assert!(
            name.starts_with("find_e_") && name.len() == longest,
            "{name}"
        );
    }

    #[test]
    fn a_prefix_in_snake_case_stays_with_its_connector_and_never_starts_anothers() {
        let mut assigned = Names::new();
        let mut prefix = |name: &str, leads: &str| assign_prefix(name, leads, &mut assigned);
        for _ in 0..2 {
            assert_eq!(prefix("Google Drive", "1"), "google_drive");
            assert_eq!(prefix("google-drive", "2"), "google_drive2");
            assert_eq!(prefix("pub", "3"), "pub");
            assert_eq!(prefix("pub-test", "4"), "pubtest2");
            assert_eq!(prefix("my_test", "5"), "my_test");
            assert_eq!(prefix("my", "6"), "my2");
            assert_eq!(prefix("my-test", "8"), "my_test2");
            assert_eq!(prefix("日本語", "7"), "connector");
        }
    }

    #[test]
    fn a_thread_from_before_keeps_the_prefixes_it_knows() {
        let saved = [("tracker", "1"), ("tracker-2", "2"), ("my-notes", "3")];
        let saved = saved.map(|(name, leads)| (name.to_owned(), leads.to_owned()));
        let mut assigned = Names::from(saved.clone());
        let mut prefix = |name: &str, leads: &str| assign_prefix(name, leads, &mut assigned);
        assert_eq!(prefix("Tracker", "2"), "tracker-2");
        assert_eq!(prefix("My notes", "3"), "my-notes");
        assert_eq!(prefix("Tracker", "4"), "tracker2");
        assert_eq!(prefix("My notes", "5"), "my_notes2");
    }

    #[test]
    fn an_extensions_server_keeps_its_name_if_the_new_one_would_be_misread() {
        for (own, given) in [
            ("ios-simulator", "ios_simulator"),
            ("meh-connectors", "meh-connectors"),
            ("docs-meh", "docs-meh"),
            ("docs--search", "docs--search"),
        ] {
            assert_eq!(extension_server_name(own), given);
        }
    }

    #[test]
    fn an_address_starts_with_what_an_address_may_start_with() {
        assert_eq!(scheme("My notes_2"), "my-notes-2");
        assert_eq!(scheme("1password"), "c1password");
    }
}
