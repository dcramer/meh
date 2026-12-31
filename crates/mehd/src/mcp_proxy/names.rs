use crate::store::connector_names::Names;
use meh_link::{
    icons::sum_of,
    servers::{MEH, as_agents_know, plain_name},
};
use std::collections::BTreeSet;

const LONGEST_WITH_ITS_SERVER: usize = 64 - "mcp___meh__".len();
const LONGEST_CONNECTOR: usize = 20;
const SUM: usize = 6;
const OF_MEHS_TOOLS: &str = "skill";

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
    let mut start = match whole.len() <= longest {
        true => whole,
        false => format!("{:.LONGEST_CONNECTOR$}_{plain}", prefix),
    };
    start.truncate(longest - SUM - 1);
    let mut sum = sum_of(format!("{leads}/{name}").as_bytes());
    sum.truncate(SUM);
    let short = format!("{start}_{sum}");
    taken.insert(short.clone());
    short
}

fn as_identifier(name: &str) -> String {
    let is_kept = |c: char| c.is_ascii_alphanumeric() || c == '_';
    name.chars()
        .map(|c| if is_kept(c) { c } else { '_' })
        .collect()
}

pub fn find_listed<'a>(
    listed: impl Iterator<Item = &'a str> + Clone,
    reported: &str,
) -> Option<&'a str> {
    if let Some(exact) = listed.clone().find(|name| *name == reported) {
        return Some(exact);
    }
    let mut alike = listed.filter(|name| as_identifier(name) == reported);
    let only = alike.next()?;
    alike.next().is_none().then_some(only)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_daemon_common::mcp_servers::server_names::assign_name;
    use meh_link::servers::{CONNECTORS, CONNECTORS_BEFORE};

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
    fn a_name_that_a_thread_knows_stays_with_the_connector_that_had_it() {
        let mut began_with = Names::new();
        let mut name = |leads: &str| assign_name("Tracker", leads, &mut began_with);
        assert_eq!(name("connector/1"), "tracker");
        assert_eq!(name("connector/2"), "tracker-2");
        assert_eq!(name("connector/3"), "tracker-3");
        assert_eq!(name("connector/1"), "tracker");
        assert_eq!(name("connector/2"), "tracker-2");
    }

    #[test]
    fn an_address_starts_with_what_an_address_may_start_with() {
        assert_eq!(scheme("My notes_2"), "my-notes-2");
        assert_eq!(scheme("1password"), "c1password");
    }
}
