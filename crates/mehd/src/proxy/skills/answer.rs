use super::{SHEET, TOOL, asked::Wanted};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::PathBuf,
};

const LONGEST_TEXT: usize = 100_000;
const MOST_NAMED: usize = 40;
const TO_RUN: &str = "scripts/";

pub struct Read {
    pub from: String,
    pub all: Vec<String>,
    pub there: BTreeSet<String>,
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

fn how_to_get(not_yet: &[&str]) -> String {
    let to_run = |path: &&&str| path.starts_with(TO_RUN);
    let to_read = not_yet.iter().find(|path| !to_run(path));
    let to_read = to_read.map(|path| format!("a file to read it, such as [\"{path}\"]"));
    let to_run = not_yet.iter().find(to_run);
    let to_run = to_run.map(|_| format!("a folder to run what's in it, such as [\"{TO_RUN}\"]"));
    let ways: Vec<_> = to_read.into_iter().chain(to_run).collect();
    format!(
        "Not on disk yet. With {TOOL} and \"files\", name {}:\n{}",
        ways.join(", or "),
        by_folder(not_yet)
    )
}

#[derive(Default)]
struct Texts<'a> {
    shown: Vec<(&'a str, String)>,
    too_long: Vec<&'a str>,
    not_text: Vec<&'a str>,
}

impl Texts<'_> {
    fn told(self) -> Vec<String> {
        let mut parts = vec![];
        for (paths, why) in [
            (self.too_long, "Too long to show here"),
            (self.not_text, "Not text"),
        ] {
            if !paths.is_empty() {
                parts.push(format!("{why}, but in its folder: {}.", some_of(&paths)));
            }
        }
        let is_alone = self.shown.len() == 1;
        let shown = self.shown.into_iter().map(|(path, text)| match is_alone {
            true => text,
            false => format!("=== {path} ===\n{text}"),
        });
        parts.extend(shown);
        parts
    }
}

impl Read {
    fn texts(&self) -> io::Result<Texts<'_>> {
        let (mut texts, mut room) = (Texts::default(), LONGEST_TEXT);
        let to_read = self.wanted.to_read.iter();
        for path in to_read.filter(|path| self.there.contains(*path)) {
            match String::from_utf8(fs::read(self.place.join(path))?) {
                Ok(text) if text.len() <= room => {
                    room -= text.len();
                    texts.shown.push((path, text));
                }
                Ok(_) => texts.too_long.push(path),
                Err(_) => texts.not_text.push(path),
            }
        }
        Ok(texts)
    }

    pub fn told(self) -> io::Result<Told> {
        let texts = self.texts()?;
        let is_loaded =
            self.there.contains(SHEET) && self.wanted.to_read.iter().any(|it| it == SHEET);
        let lacking = self.wanted.paths.difference(&self.there);
        let lacking: Vec<_> = lacking.map(String::as_str).collect();
        let there: Vec<_> = self.there.iter().map(String::as_str).collect();
        let not_yet = self.all.iter().filter(|path| !self.there.contains(*path));
        let mut not_yet: Vec<_> = not_yet.map(String::as_str).collect();
        not_yet.sort_unstable();

        let mut parts = vec![format!(
            "From {}. Its folder is {}. It's read-only, so copy a file before you change it.",
            self.from,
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
            parts.push(how_to_get(&not_yet));
        }
        parts.extend(texts.told());
        if is_loaded && !not_yet.is_empty() {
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

    #[test]
    fn a_folder_is_only_suggested_for_what_can_be_run() {
        let both = how_to_get(&["references/a.md", "references/b.md", "scripts/run.py"]);
        assert!(
            both.contains(r#"["references/a.md"], or a folder"#),
            "{both}"
        );
        assert!(both.contains(r#"["scripts/"]"#), "{both}");
        let texts = how_to_get(&["references/a.md"]);
        assert!(!texts.contains("a folder"), "{texts}");
        let scripts = how_to_get(&["scripts/run.py"]);
        assert!(!scripts.contains("a file to read"), "{scripts}");
    }

    #[test]
    fn files_are_shown_while_theres_room_and_the_rest_are_named() {
        let folder = meh_testing::Folder::new();
        let half = "x".repeat(LONGEST_TEXT / 2);
        let files = [
            (SHEET, half.as_bytes()),
            ("long.md", &[b'y'; LONGEST_TEXT / 2 + 1]),
            ("short.md", b"Short."),
            ("logo.png", b"\x89PNG"),
        ];
        for (path, content) in files {
            fs::write(folder.join(path), content).unwrap();
        }
        let all: Vec<_> = files.iter().map(|(path, _)| (*path).to_owned()).collect();
        let read = |to_read: &[String]| {
            let read = Read {
                from: "the connector Acme".into(),
                all: all.clone(),
                there: all.iter().cloned().collect(),
                wanted: Wanted {
                    to_read: to_read.to_vec(),
                    ..Wanted::default()
                },
                why_not: None,
                place: folder.join(""),
            };
            read.told().unwrap().words
        };
        let said = read(&all);
        assert!(
            said.contains("Too long to show here, but in its folder: long.md."),
            "{said}"
        );
        assert!(
            said.contains("Not text, but in its folder: logo.png."),
            "{said}"
        );
        assert!(said.contains(&format!("=== {SHEET} ===\n{half}")), "{said}");
        assert!(said.ends_with("=== short.md ===\nShort."), "{said}");
        let alone = read(&["short.md".to_owned()]);
        assert!(
            alone.ends_with("\n\nShort.") && !alone.contains("==="),
            "{alone}"
        );
    }
}
