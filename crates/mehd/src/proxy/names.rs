use super::plain_name;
use meh_link::icons::sum_of;
use std::collections::BTreeSet;

const LONGEST: usize = 64 - "mcp__connectors_meh__".len();
const LONGEST_CONNECTOR: usize = 20;
const SUM: usize = 6;

pub fn prefix(connector: &str) -> String {
    plain_name(connector).to_ascii_lowercase()
}

pub fn scheme(connector: &str) -> String {
    let name = prefix(connector).replace('_', "-");
    match name.starts_with(|first: char| first.is_ascii_alphabetic()) {
        true => name,
        false => format!("c{name}"),
    }
}

pub fn in_one_server(
    connector: &str,
    leads: &str,
    name: &str,
    taken: &mut BTreeSet<String>,
) -> String {
    let (prefix, plain) = (prefix(connector), plain_name(name));
    let whole = format!("{prefix}_{plain}");
    if whole.len() <= LONGEST && taken.insert(whole.clone()) {
        return whole;
    }
    let mut start = match whole.len() <= LONGEST {
        true => whole,
        false => format!("{:.LONGEST_CONNECTOR$}_{plain}", prefix),
    };
    start.truncate(LONGEST - SUM - 1);
    let mut sum = sum_of(format!("{leads}/{name}").as_bytes());
    sum.truncate(SUM);
    let short = format!("{start}_{sum}");
    taken.insert(short.clone());
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tools_name_starts_with_its_connectors_and_fits_every_agent() {
        let mut taken = BTreeSet::new();
        let mut name = |connector: &str, name: &str| {
            in_one_server(
                connector,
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
            shortened.starts_with("sentry_find_everything_there_is_abou_"),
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
    fn two_tools_never_get_one_name() {
        let mut taken = BTreeSet::new();
        let mut name =
            |connector: &str, name: &str| in_one_server(connector, connector, name, &mut taken);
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
    fn an_address_starts_with_what_an_address_may_start_with() {
        assert_eq!(scheme("My notes_2"), "my-notes-2");
        assert_eq!(scheme("1password"), "c1password");
    }
}
