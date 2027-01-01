use crate::{
    mcp_proxy::names::{shorten_with_sum, snake_case},
    store::connector_names::Names,
};
use meh_daemon_common::mcp_servers::{ServerConfig, ServerSource};
use meh_link::servers::{as_agents_know, plain_name, reserved_names};
use std::{collections::BTreeSet, iter::once};

const LONGEST_CONNECTOR: usize = 20;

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

fn extension_server_name(own: &str) -> String {
    let name = own.replace('-', "_");
    let is_ours = name.ends_with("_meh") || reserved_names().any(|ours| ours == name);
    let keeps_its_own = is_ours || name.contains("__");
    if keeps_its_own { own.to_owned() } else { name }
}

pub fn is_program_called(config: &ServerConfig, name: &str) -> bool {
    matches!(config.source, ServerSource::Extension { .. })
        && (config.name == name || extension_server_name(&config.name) == name)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_proxy::names::longest_in;
    use meh_link::servers::CONNECTORS;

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
    fn an_address_starts_with_what_an_address_may_start_with() {
        assert_eq!(scheme("My notes_2"), "my-notes-2");
        assert_eq!(scheme("1password"), "c1password");
    }
}
