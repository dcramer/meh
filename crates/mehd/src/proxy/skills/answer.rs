use crate::{mcp::skills::SHEET, outpost::skills::kept::File};
use std::{collections::BTreeMap, path::Path};

const LONGEST_SHEET: usize = 100_000;
const MOST_NAMED: usize = 40;
const KB: usize = 1000;

fn size(bytes: usize) -> String {
    match bytes {
        0..KB => format!("{bytes} bytes"),
        _ if bytes < KB * KB => format!("{} KB", bytes.div_ceil(KB)),
        _ => format!("{} MB", bytes.div_ceil(KB * KB)),
    }
}

fn some_of(names: &[String]) -> String {
    let shown = names[..names.len().min(MOST_NAMED)].join(", ");
    match names.len().saturating_sub(MOST_NAMED) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

fn by_folder(files: &[&File]) -> String {
    let mut folders: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for file in files {
        let (folder, name) = file.path.split_once('/').unwrap_or(("", file.path));
        let named = format!("{name} ({})", size(file.content.len()));
        folders.entry(folder).or_default().push(named);
    }
    let lines = folders.into_iter().map(|(folder, names)| match folder {
        "" => format!("- {}", some_of(&names)),
        _ => format!("- {folder}/: {}", some_of(&names)),
    });
    lines.collect::<Vec<_>>().join("\n")
}

pub fn told(from: &str, place: &Path, files: &[File]) -> String {
    let (sheet, others): (Vec<_>, Vec<_>) = files.iter().partition(|file| file.path == SHEET);
    let mut parts = vec![format!(
        "From {from}. All its files are in {}. They're read-only, so copy one before you change it.",
        place.display()
    )];
    if !others.is_empty() {
        parts.push(format!("Beside {SHEET}:\n{}", by_folder(&others)));
    }
    let sheet = sheet.first().map_or(&[][..], |sheet| sheet.content);
    parts.push(match sheet.len() > LONGEST_SHEET {
        true => format!("{SHEET} is too long to show here. Read it there before you go on."),
        false => String::from_utf8_lossy(sheet).into_owned(),
    });
    parts.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(sheet: &str, others: &[&str]) -> String {
        let file = |path, content| File {
            path,
            content,
            runs: false,
        };
        let others = others.iter().map(|path| file(path, &[0; 1500][..]));
        let files: Vec<_> = [file(SHEET, sheet.as_bytes())]
            .into_iter()
            .chain(others)
            .collect();
        super::told("the connector Acme", Path::new("/files/it"), &files)
    }

    #[test]
    fn it_says_whats_in_the_folder_and_ends_with_the_instructions() {
        let said = told("Do it.", &["a.md", "scripts/lib/x.py", "scripts/run.py"]);
        let listed = "SKILL.md:\n- a.md (2 KB)\n- scripts/: lib/x.py (2 KB), run.py (2 KB)";
        assert!(said.contains(listed), "{said}");
        assert!(
            said.contains("are in /files/it. ") && said.ends_with("\n\nDo it."),
            "{said}"
        );
        assert!(!told("Do it.", &[]).contains("Beside"));
        let many: Vec<_> = (0..MOST_NAMED + 2).map(|n| n.to_string()).collect();
        let many: Vec<_> = many.iter().map(String::as_str).collect();
        assert!(told("Do it.", &many).contains(" and 2 more"));
    }

    #[test]
    fn instructions_that_are_too_long_are_read_in_the_folder() {
        let said = told(&"x".repeat(LONGEST_SHEET + 1), &[]);
        assert!(said.ends_with("Read it there before you go on."));
    }

    #[test]
    fn sizes_are_short() {
        let sizes = [0, 999, 1000, 1001, 999_999, 1_000_001].map(size);
        assert_eq!(
            sizes,
            ["0 bytes", "999 bytes", "1 KB", "2 KB", "1000 KB", "2 MB"]
        );
    }
}
