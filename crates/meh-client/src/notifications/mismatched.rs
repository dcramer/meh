use super::Line;
use crate::underway;
use meh_link::{
    api::{
        Index,
        mismatches::{FoundMismatch, Mismatch, Was},
    },
    shared::{SkillsFrom, Whose},
};
use meh_proto::thread::State;
use std::collections::BTreeMap;

const NAMED: usize = 2;
const NEVER_GIVEN: &str = "Agents never get a damaged copy";

fn source(index: &Index, from: &SkillsFrom) -> Option<String> {
    match from {
        SkillsFrom::Connector(Whose::Connector(id)) => {
            let its = index.state.connectors.get(id)?;
            Some(its.name.clone())
        }
        SkillsFrom::Connector(Whose::Extension(id)) => {
            Some(index.state.extension_name(id.as_str()))
        }
        SkillsFrom::Repository(repository) => Some(underway::repository_name(index, repository)),
    }
}

fn skill(index: &Index, name: &str, from: &SkillsFrom) -> String {
    match source(index, from) {
        Some(source) => format!("{name} from {source}"),
        None => name.to_owned(),
    }
}

fn words_of(files: &BTreeMap<String, Was>, has_more: bool) -> Option<String> {
    let said = files.iter().map(|(path, was)| match was {
        Was::Missing => format!("{path} was missing"),
        Was::Added => format!("{path} was added"),
        Was::Changed | Was::Unknown => format!("{path} changed"),
    });
    let named: Vec<_> = said.take(NAMED).collect();
    let more = files.len().saturating_sub(NAMED);
    let words = named.join(", ");
    match (words.is_empty(), more, has_more) {
        (true, ..) => None,
        (_, _, true) => Some(format!("{words} and many more")),
        (_, 0, false) => Some(words),
        (_, more, false) => Some(format!("{words} and {more} more")),
    }
}

pub(super) fn line(index: &Index, is: &FoundMismatch, when: String) -> Option<Line> {
    let (title, words) = match &is.what {
        Mismatch::Files {
            from,
            name,
            files,
            has_more,
        } => {
            let skill = skill(index, name, from);
            let words = words_of(files, *has_more);
            (format!("Found changes in {skill}"), words)
        }
        Mismatch::Copy { from, name } => {
            let its = match name {
                Some(name) => skill(index, name, from),
                None => source(index, from)?,
            };
            let title = format!("Found a damaged copy of {its}");
            (title, Some(NEVER_GIVEN.to_owned()))
        }
        Mismatch::Unknown => return None,
    };
    Some(Line {
        id: is.id.clone(),
        thread: None,
        title,
        within: None,
        what: "Skill files".into(),
        words,
        detail: underway::on_devices(index, &[is.on]).unwrap_or_default(),
        icon: "file",
        tone: None,
        when,
        state: State::Quiet,
        can_read: false,
        can_put_back: false,
        can_restore: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::id::DeviceId;

    fn said(index: &Index, what: Mismatch) -> Option<(String, Option<String>, String)> {
        let is = FoundMismatch {
            id: "a".into(),
            at_ms: 1,
            on: DeviceId::made_at(1),
            what,
        };
        let line = line(index, &is, "2m".into())?;
        Some((line.title.clone(), line.words.clone(), line.aloud()))
    }

    #[test]
    fn it_says_which_files_and_never_who_did_it() {
        let bench = Bench::new();
        let from = || SkillsFrom::Repository("acme/skills".into());
        let files = |all: &[(&str, Was)]| {
            let all = all.iter().map(|(path, was)| ((*path).to_owned(), *was));
            Mismatch::of_files(from(), "ship", all)
        };
        let words = |what| said(&bench.index, what).unwrap().1.unwrap();
        let (one, two) = (("a.md", Was::Changed), ("b.sh", Was::Missing));
        let (title, _, aloud) = said(&bench.index, files(&[one])).unwrap();
        assert_eq!(title, "Found changes in ship from acme/skills");
        assert!(aloud.contains("a.md changed"), "{aloud}");
        assert_eq!(words(files(&[one, two])), "a.md changed, b.sh was missing");
        let three = [one, two, ("c.py", Was::Added)];
        let its = words(files(&three));
        assert_eq!(its, "a.md changed, b.sh was missing and 1 more");
        let many = (0..30).map(|n| (format!("{n:02}.md"), Was::Added));
        let its = words(Mismatch::of_files(from(), "ship", many));
        assert_eq!(its, "00.md was added, 01.md was added and many more");

        let copy = |name: Option<&str>| Mismatch::Copy {
            from: from(),
            name: name.map(str::to_owned),
        };
        let title = |what| said(&bench.index, what).unwrap().0;
        assert_eq!(title(copy(None)), "Found a damaged copy of acme/skills");
        let its = title(copy(Some("ship")));
        assert_eq!(its, "Found a damaged copy of ship from acme/skills");
        assert_eq!(said(&bench.index, Mismatch::Unknown), None);
    }
}
