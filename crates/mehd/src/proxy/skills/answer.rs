use super::{SHEET, TOOL, asked::Wanted};
use crate::connectors::given::Given;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

const LONGEST_TEXT: usize = 100_000;
const MOST_NAMED: usize = 40;

pub struct Read<'a> {
    pub given: &'a Given,
    pub all: Vec<String>,
    pub there: BTreeSet<String>,
    pub loads: bool,
    pub wanted: Wanted,
    pub why_not: Option<String>,
    pub place: PathBuf,
}

pub struct Told {
    pub words: String,
    pub lacks_something: bool,
}

fn some_of(names: &[&str]) -> String {
    let shown = names[..names.len().min(MOST_NAMED)].join(", ");
    match names.len().saturating_sub(MOST_NAMED) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

fn by_folder(paths: &[&str]) -> String {
    let mut folders: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for path in paths {
        let (folder, name) = path.split_once('/').unwrap_or(("", path));
        folders.entry(folder).or_default().push(name);
    }
    let lines = folders.into_iter().map(|(folder, names)| match folder {
        "" => format!("- {}", some_of(&names)),
        _ => format!("- {folder}/ ({}): {}", names.len(), some_of(&names)),
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn shown(place: &Path) -> io::Result<String> {
    let path = place.display();
    Ok(match String::from_utf8(fs::read(place)?) {
        Ok(text) if text.len() <= LONGEST_TEXT => text,
        Ok(_) => format!("{path} is long, so read it there."),
        Err(_) => format!("{path} isn't text."),
    })
}

impl Read<'_> {
    fn text(&self) -> io::Result<Option<String>> {
        let mut others = self.wanted.paths.iter().filter(|path| *path != SHEET);
        let only = others.next().filter(|_| others.next().is_none());
        let shows = match self.loads {
            true => Some(SHEET),
            false => only.map(String::as_str),
        };
        let shows = shows.filter(|path| self.there.contains(*path));
        shows.map(|path| shown(&self.place.join(path))).transpose()
    }

    pub fn told(self) -> io::Result<Told> {
        let text = self.text()?;
        let lacking = self.wanted.paths.difference(&self.there);
        let lacking: Vec<_> = lacking.map(String::as_str).collect();
        let there: Vec<_> = self.there.iter().map(String::as_str).collect();
        let not_yet = self.all.iter().filter(|path| !self.there.contains(*path));
        let mut not_yet: Vec<_> = not_yet.map(String::as_str).collect();
        not_yet.sort_unstable();

        let mut parts = vec![format!(
            "From the connector {}, over MCP. Its folder is {}. It's read-only, so copy a file \
             before you change it.",
            self.given.serving.name,
            self.place.display()
        )];
        if !self.wanted.unknown.is_empty() {
            let unknown: Vec<_> = self.wanted.unknown.iter().map(String::as_str).collect();
            parts.push(format!("It has no {}.", some_of(&unknown)));
        }
        if !lacking.is_empty() {
            let why = self.why_not.as_deref();
            parts.push(format!(
                "Couldn't get {}: {}. Ask again to go on.",
                some_of(&lacking),
                why.unwrap_or("the connector took too long")
            ));
        }
        if !there.is_empty() {
            parts.push(format!("On disk:\n{}", by_folder(&there)));
        }
        if !not_yet.is_empty() {
            parts.push(format!(
                "Not on disk yet. Get what you need with {TOOL} and \"files\", such as \
                 [\"{}\"]:\n{}",
                match not_yet.iter().find_map(|path| path.split_once('/')) {
                    Some((folder, _)) => format!("{folder}/"),
                    None => not_yet[0].to_owned(),
                },
                by_folder(&not_yet)
            ));
        }
        let shows_the_skill = self.loads && text.is_some();
        parts.extend(text);
        if shows_the_skill && !not_yet.is_empty() {
            parts.push(format!(
                "Only the files listed as on disk are there. Before you run a script, get its \
                 whole folder with {TOOL}."
            ));
        }
        Ok(Told {
            words: parts.join("\n\n"),
            lacks_something: !lacking.is_empty() || !self.wanted.unknown.is_empty(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_listed_by_folder_and_never_all_of_very_many() {
        let few = ["a.md", "scripts/lib/x.py", "scripts/run.py"];
        let said = "- a.md\n- scripts/ (2): lib/x.py, run.py";
        assert_eq!(by_folder(&few), said);
        let many: Vec<_> = (0..MOST_NAMED + 2).map(|n| n.to_string()).collect();
        let many: Vec<_> = many.iter().map(String::as_str).collect();
        assert!(by_folder(&many).ends_with(" and 2 more"));
    }
}
