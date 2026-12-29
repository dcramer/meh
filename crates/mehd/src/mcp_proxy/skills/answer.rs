use crate::local_device::skills::storage::SkillFile;
use meh_daemon_common::mcp::skills::SHEET;
use serde::Serialize;
use std::{ops::Not, path::Path};

const LONGEST_SHEET: usize = 100_000;
const MOST_NAMED: usize = 40;
const KB: usize = 1000;

#[derive(Serialize)]
struct SkillLoaded<'a> {
    source: &'a str,
    dir: String,
    read_only: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files_omitted: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions: Option<String>,
    #[serde(skip_serializing_if = "Not::not")]
    instructions_too_long: bool,
}

fn size(bytes: usize) -> String {
    match bytes {
        0..KB => format!("{bytes} bytes"),
        _ if bytes < KB * KB => format!("{} KB", bytes.div_ceil(KB)),
        _ => format!("{} MB", bytes.div_ceil(KB * KB)),
    }
}

pub fn told(from: &str, place: &Path, files: &[SkillFile]) -> String {
    let (sheet, others): (Vec<_>, Vec<_>) = files.iter().partition(|file| file.path == SHEET);
    let mut named: Vec<String> = others
        .iter()
        .map(|file| format!("{} ({})", file.path, size(file.content.len())))
        .collect();
    named.sort();
    let files_omitted = named.len().checked_sub(MOST_NAMED).filter(|&n| n > 0);
    named.truncate(MOST_NAMED);
    let sheet = sheet.first().map_or(&[][..], |sheet| sheet.content);
    let (instructions, instructions_too_long) = match sheet.len() > LONGEST_SHEET {
        true => (None, true),
        false => (Some(String::from_utf8_lossy(sheet).into_owned()), false),
    };
    serde_json::to_string(&SkillLoaded {
        source: from,
        dir: place.display().to_string(),
        read_only: true,
        files: named,
        files_omitted,
        instructions,
        instructions_too_long,
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn told(sheet: &str, others: &[&str]) -> Value {
        let file = |path, content| SkillFile {
            path,
            content,
            executable: false,
        };
        let others = others.iter().map(|path| file(path, &[0; 1500][..]));
        let files: Vec<_> = [file(SHEET, sheet.as_bytes())]
            .into_iter()
            .chain(others)
            .collect();
        let raw = super::told("the connector Acme", Path::new("/files/it"), &files);
        serde_json::from_str(&raw).unwrap()
    }

    #[test]
    fn it_says_whats_in_the_folder_and_ends_with_the_instructions() {
        let said = told("Do it.", &["a.md", "scripts/lib/x.py", "scripts/run.py"]);
        assert_eq!(
            said,
            json!({
                "source": "the connector Acme",
                "dir": "/files/it",
                "read_only": true,
                "files": [
                    "a.md (2 KB)",
                    "scripts/lib/x.py (2 KB)",
                    "scripts/run.py (2 KB)"
                ],
                "instructions": "Do it."
            })
        );
        assert!(told("Do it.", &[]).get("files").is_none());
        let many: Vec<_> = (0..MOST_NAMED + 2).map(|n| n.to_string()).collect();
        let many: Vec<_> = many.iter().map(String::as_str).collect();
        assert_eq!(told("Do it.", &many)["files_omitted"], 2);
    }

    #[test]
    fn instructions_that_are_too_long_are_read_in_the_folder() {
        let said = told(&"x".repeat(LONGEST_SHEET + 1), &[]);
        assert_eq!(said["instructions_too_long"], true);
        assert!(said.get("instructions").is_none());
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
