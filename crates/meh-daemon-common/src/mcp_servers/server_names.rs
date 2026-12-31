use meh_link::servers::as_agents_know;
use std::collections::BTreeMap;

pub fn assign_name(
    connector: &str,
    leads: &str,
    assigned: &mut BTreeMap<String, String>,
) -> String {
    let own = as_agents_know(connector);
    let others = (2..).map(|n| format!("{own}-{n}"));
    let mut names = std::iter::once(own.clone()).chain(others);
    let is_free = |name: &String| assigned.get(name).is_none_or(|its| its == leads);
    let name = names.find(is_free).expect("there's always another number");
    assigned.insert(name.clone(), leads.to_owned());
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_with_the_connector_that_had_it() {
        let mut assigned = BTreeMap::new();
        let mut name = |leads: &str| assign_name("Tracker", leads, &mut assigned);
        assert_eq!(name("connector/1"), "tracker");
        assert_eq!(name("connector/2"), "tracker-2");
        assert_eq!(name("connector/3"), "tracker-3");
        assert_eq!(name("connector/1"), "tracker");
        assert_eq!(name("connector/2"), "tracker-2");
    }
}
