use crate::{active_updates::source_name, agents};
use meh_link::{
    api::{Index, updates::FoundUpdates},
    shared::SkillOrigin,
};

pub fn said(index: &Index, found: &FoundUpdates) -> String {
    let release = found
        .release
        .iter()
        .map(|its| format!("{its} is available"));
    let trouble = found.release_trouble.iter();
    let trouble = trouble.map(|why| format!("Couldn't check for meh updates: {why}"));
    let mut said: Vec<_> = release.chain(trouble).collect();
    said.extend(agents::found(index, &found.agents));
    for (repository, its) in &found.skills {
        let name = source_name(index, &SkillOrigin::Repository(repository.clone()));
        if its.is_newer {
            said.push(format!("{name} has an update"));
        } else if its.trouble.is_some() {
            said.push(format!("Couldn't check {name}"));
        }
    }
    let commands = found.commands.keys();
    said.extend(commands.map(|name| format!("The {name} command has an update")));
    if found.extensions_trouble.is_some() {
        said.push("Couldn't check your extensions".to_owned());
    }
    match said.is_empty() {
        _ if found.is_still_looking => {
            said.push("Still checking the rest".to_owned());
            said.join(". ")
        }
        true => "Nothing new".to_owned(),
        false => said.join(". "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::{NewestAgent, updates::FoundSkills};

    #[test]
    fn one_check_says_what_it_found_and_what_it_couldnt_check() {
        let index = Index::default();
        let mut found = FoundUpdates::default();
        assert_eq!(said(&index, &found), "Nothing new");
        let trouble = |why: &str| Some(why.to_owned());
        found.release = Some("0.2.0".into());
        let codex = NewestAgent {
            trouble: trouble("no network"),
            ..NewestAgent::default()
        };
        found.agents.insert("Codex".into(), codex);
        let skills = [
            ("acme/skills", true, None),
            ("vendor/skills", false, trouble("no network")),
            ("other/skills", false, None),
        ];
        found.skills = skills
            .map(|(name, is_newer, trouble)| (name.to_owned(), FoundSkills { is_newer, trouble }))
            .into();
        found.commands.insert("gh".into(), "2.9.0".into());
        let all = "0.2.0 is available. Couldn't check Codex. acme/skills has an update. \
                   Couldn't check vendor/skills. The gh command has an update";
        assert_eq!(said(&index, &found), all);
        found.extensions_trouble = trouble("no network");
        found.is_still_looking = true;
        let rest = "Couldn't check your extensions. Still checking the rest";
        assert_eq!(said(&index, &found), format!("{all}. {rest}"));
        found.release = None;
        found.release_trouble = trouble("GitHub is away");
        assert!(
            said(&index, &found).starts_with("Couldn't check for meh updates: GitHub is away.")
        );
    }
}
