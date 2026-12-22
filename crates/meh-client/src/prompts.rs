use crate::compose::below;

pub const NEW_SKILL: &str = "Add a skill to this project: ";
pub const WRITE_INSTRUCTIONS: &str = "Write an AGENTS.md for this project.";

pub fn edit_skill(name: &str) -> String {
    format!("Edit the skill {name} in this project: ")
}

pub fn edit_file(path: &str) -> String {
    format!("Edit {path} in this project: ")
}

pub fn fix_setup(script: &str, failed_in: Option<&str>) -> String {
    let fails = format!("This project's setup script fails when a thread starts: `{script}`.");
    let failed_in = failed_in.map(|title| format!(" It last did in the thread \"{title}\"."));
    let failed_in = failed_in.unwrap_or_default();
    format!("{fails}{failed_in} Find out why, and fix it.")
}

pub fn put_in(typed: &str, untouched: Option<&str>, words: &str) -> String {
    let same = |one: &str, other: &str| one.trim() == other.trim();
    if same(typed, words) || untouched.is_some_and(|before| same(typed, before)) {
        return words.to_owned();
    }
    let ends_with_it = typed.trim_end().ends_with(words.trim_end());
    match ends_with_it {
        true => typed.to_owned(),
        false => below(typed, words),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_someone_typed_stays_and_an_untouched_prompt_makes_room() {
        let ship = edit_skill("ship");
        assert_eq!(put_in("", None, &ship), ship);
        assert_eq!(put_in(ship.trim(), None, &ship), ship);
        let test = edit_skill("test");
        assert_eq!(put_in(&ship, Some(&ship), &test), test);
        let typed = format!("{ship}say why");
        assert_eq!(
            put_in(&typed, Some(&ship), &test),
            format!("{typed}\n\n{test}")
        );
        let both = format!("Fix the race\n\n{test}");
        assert_eq!(put_in("Fix the race", None, &test), both);
        assert_eq!(put_in(&both, Some(&test), &test), both, "only once");
    }

    #[test]
    fn a_failed_setup_names_its_script_and_the_thread_to_look_at() {
        let words = fix_setup("npm ci", Some("Mend the race"));
        assert!(words.contains("`npm ci`") && words.contains("\"Mend the race\""));
        assert!(!fix_setup("npm ci", None).contains("thread \""));
    }
}
