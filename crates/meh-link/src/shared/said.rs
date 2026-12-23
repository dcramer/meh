const MOST_NAMES: usize = 3;
const NOT_A_NAME: [&str; 3] = ["tagged ", "projects in ", "chats in "];

pub(crate) fn some_of(mut names: Vec<String>) -> String {
    let more = names.len().saturating_sub(MOST_NAMES);
    if more == 0 {
        return names.join(", ");
    }
    names.truncate(MOST_NAMES - 1);
    format!("{} and {} more", names.join(", "), more + 1)
}

pub(crate) fn all_but(all: &str, off: Vec<String>, back: Vec<String>) -> String {
    let and = if off.is_empty() { "and" } else { "but" };
    let said = but_not(all.to_owned(), off);
    match (back.is_empty(), and) {
        (true, _) => said,
        (false, "and") => format!("{said} and {}", some_of(back)),
        (false, _) => format!("{said}, but {}", some_of(back)),
    }
}

pub(crate) fn but_not(on: String, off: Vec<String>) -> String {
    let is_a_name = !NOT_A_NAME.iter().any(|its| on.starts_with(its));
    let on = match on.split_at_checked(1) {
        Some((first, rest)) if !is_a_name => first.to_uppercase() + rest,
        _ => on,
    };
    match off.is_empty() {
        true => on,
        false => format!("{on}, not {}", some_of(off)),
    }
}
