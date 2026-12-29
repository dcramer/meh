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
