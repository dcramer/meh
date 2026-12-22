use crate::mcp::skills::{File, SHEET};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path};

#[derive(Clone)]
pub struct Asked {
    pub skill: String,
    files: Vec<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Wanted {
    pub paths: BTreeSet<String>,
    pub unknown: Vec<String>,
}

fn tidy(path: &str) -> String {
    let parts = path.trim().split('/').enumerate();
    let parts = parts.filter(|(at, part)| *part != "." && (*at == 0 || !part.is_empty()));
    parts.map(|(_, part)| part).collect::<Vec<_>>().join("/")
}

impl Asked {
    pub fn read(arguments: &Value) -> Self {
        let skill = arguments["skill"].as_str().unwrap_or_default().trim();
        let one = |of: &Value| of.as_str().map(str::to_owned);
        let listed = arguments["files"].as_array().into_iter().flatten();
        let alone = [&arguments["files"], &arguments["file"]].into_iter();
        let files = listed.chain(alone).filter_map(one);
        let files = files.filter(|path| !path.trim().is_empty());
        Self {
            skill: skill.trim_start_matches(['$', '/']).to_owned(),
            files: files.map(|path| tidy(&path)).collect(),
        }
    }

    pub fn is_for_the_skill_itself(&self) -> bool {
        self.files.is_empty() || self.files.iter().any(|path| path == SHEET)
    }

    pub fn finds(&self, files: &[File]) -> Wanted {
        let mut wanted = Wanted::default();
        for asked in &self.files {
            let is_in = |file: &&File| Path::new(&file.path).starts_with(asked);
            let its: Vec<_> = files.iter().filter(is_in).collect();
            if its.is_empty() {
                wanted.unknown.push(asked.clone());
            }
            wanted
                .paths
                .extend(its.into_iter().map(|file| file.path.clone()));
        }
        wanted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::skills::Resource;
    use serde_json::json;

    fn finds(arguments: Value) -> (String, String) {
        let is = Resource {
            uri: String::new(),
            digest: String::new(),
            size: 0,
        };
        let all = ["SKILL.md", "a.md", "scripts/lib/x.py", "scripts/run.py"];
        let files = all.map(|path| File {
            path: path.to_owned(),
            is: &is,
        });
        let found = Asked::read(&arguments).finds(&files);
        let paths: Vec<_> = found.paths.into_iter().collect();
        (paths.join(" "), found.unknown.join(" "))
    }

    #[test]
    fn files_and_folders_are_found_however_they_are_written() {
        let scripts = "scripts/lib/x.py scripts/run.py";
        let all = "SKILL.md a.md scripts/lib/x.py scripts/run.py";
        for (asked, wanted, unknown) in [
            (json!({}), "", ""),
            (json!({"files": []}), "", ""),
            (json!({"files": ["a.md"]}), "a.md", ""),
            (json!({"files": "a.md"}), "a.md", ""),
            (json!({"file": "a.md"}), "a.md", ""),
            (json!({"file": ""}), "", ""),
            (
                json!({"files": ["./a.md", "scripts/lib"]}),
                "a.md scripts/lib/x.py",
                "",
            ),
            (json!({"files": ["scripts/"]}), scripts, ""),
            (json!({"files": ["scripts/."]}), scripts, ""),
            (json!({"files": ["."]}), all, ""),
            (json!({"files": ["./"]}), all, ""),
            (json!({"files": ["script", "a.md"]}), "a.md", "script"),
            (json!({"files": ["../key", "/etc"]}), "", "../key /etc"),
        ] {
            let found = finds(asked.clone());
            assert_eq!((&*found.0, &*found.1), (wanted, unknown), "{asked}");
        }
    }

    #[test]
    fn a_skill_is_loaded_when_its_sheet_is_asked_for() {
        let loads = |arguments| Asked::read(&arguments).is_for_the_skill_itself();
        assert!(loads(json!({"skill": "$a:b"})));
        assert!(loads(json!({"files": ["SKILL.md"]})));
        assert!(!loads(json!({"files": ["."]})));
        assert_eq!(Asked::read(&json!({"skill": " $a:b"})).skill, "a:b");
    }
}
