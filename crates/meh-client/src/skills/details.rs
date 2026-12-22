use super::{Listed, Origin, source};
use crate::{
    connectors::ToReview,
    link::Link,
    prompts::{edit_file, edit_skill},
};
use meh_link::{
    api::{
        Index,
        connector_skills::{
            Difference, FileToReview, GetConnectorSkillFile, SkillFile, SkillToReview,
            TurnConnectorSkill,
        },
        guide::{GetGuideFile, GetGuidePart},
        settings::{Change, Pick},
        skills::{GetSkill, GetSkillFile},
    },
    client::ClientError,
};
use meh_proto::id::ProjectId;
use std::{collections::BTreeMap, pin::Pin};

pub const SHEET: &str = "SKILL.md";
const FENCE: usize = 3;

type Asked<T> = Pin<Box<dyn Future<Output = Result<T, ClientError>> + Send>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Which {
    Connector(ToReview),
    Repository {
        id: super::Id,
        repository: String,
        skill: String,
    },
    Project {
        project: ProjectId,
        sum: String,
        path: String,
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Turn {
    Connector(TurnConnectorSkill),
    Repository(Change),
}

impl Which {
    pub fn name(&self) -> &str {
        match self {
            Self::Connector(it) => &it.name,
            Self::Repository { skill, .. } => skill,
            Self::Project { name, .. } => name,
        }
    }

    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Project { path, name, .. } => Some(path).filter(|path| *path != name),
            Self::Connector(_) | Self::Repository { .. } => None,
        }
        .map(String::as_str)
    }

    pub fn edits(&self) -> Option<(ProjectId, String)> {
        let Self::Project {
            project,
            path,
            name,
            ..
        } = self
        else {
            return None;
        };
        let words = match path == name {
            true => edit_file(path),
            false => edit_skill(name),
        };
        Some((*project, words))
    }

    pub fn origin(&self) -> Option<Origin> {
        match self {
            Self::Connector(it) => Some(Origin::Connector(it.connector)),
            Self::Repository { id, .. } => Some(Origin::Repository(*id)),
            Self::Project { .. } => None,
        }
    }

    pub fn also(&self) -> Option<Change> {
        match self {
            Self::Repository {
                repository, skill, ..
            } => Some(Change::Skills {
                repository: repository.clone(),
                pick: Pick::Also(skill.clone()),
            }),
            Self::Connector(_) | Self::Project { .. } => None,
        }
    }

    pub fn key(&self) -> String {
        match self {
            Self::Connector(it) => format!("{}:{}", it.connector, it.uri),
            Self::Repository {
                repository, skill, ..
            } => format!("{repository}:{skill}"),
            Self::Project { project, path, .. } => format!("{project}:{path}"),
        }
    }

    pub fn listed(&self, index: &Index) -> Option<Listed> {
        let its = source(index, self.origin()?)?;
        let key = self.key();
        its.skills.into_iter().find(|it| it.which.key() == key)
    }

    pub fn reads(&self, link: &Link) -> Asked<SkillToReview> {
        match self {
            Self::Connector(it) => Box::pin(link.ask(it.reads())),
            Self::Repository {
                repository, skill, ..
            } => Box::pin(link.ask(GetSkill {
                repository: repository.clone(),
                skill: skill.clone(),
            })),
            Self::Project {
                project, sum, path, ..
            } => Box::pin(link.ask(GetGuidePart {
                project: *project,
                sum: sum.clone(),
                path: path.clone(),
            })),
        }
    }

    pub fn reads_file(&self, link: &Link, sum: &str, path: &str) -> Asked<SkillFile> {
        let (sum, path) = (sum.to_owned(), path.to_owned());
        match self {
            Self::Connector(it) => Box::pin(link.ask(GetConnectorSkillFile {
                connector: it.connector,
                uri: it.uri.clone(),
                sum,
                path,
            })),
            Self::Repository {
                repository, skill, ..
            } => Box::pin(link.ask(GetSkillFile {
                repository: repository.clone(),
                skill: skill.clone(),
                sum,
                path,
            })),
            Self::Project {
                project,
                path: within,
                ..
            } => Box::pin(link.ask(GetGuideFile {
                project: *project,
                sum,
                path: within.clone(),
                file: path,
            })),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub name: String,
    pub icon: &'static str,
    pub since: Option<&'static str>,
    pub is_gone: bool,
}

pub type Folder = (String, Vec<File>);

fn read(file: &FileToReview) -> (String, File) {
    let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
    let is_words = name.ends_with(".md") || name.ends_with(".txt") || !name.contains('.');
    let its = File {
        path: file.path.clone(),
        name: name.to_owned(),
        icon: if is_words { "file-text" } else { "file-code" },
        since: match file.since_last_time {
            Difference::Changed => Some("Changed"),
            Difference::New => Some("New"),
            Difference::Gone => Some("Gone"),
            Difference::Nothing => None,
        },
        is_gone: file.since_last_time == Difference::Gone,
    };
    (folder.to_owned(), its)
}

pub fn folders(files: &[FileToReview]) -> Vec<Folder> {
    let mut folders: BTreeMap<String, Vec<File>> = BTreeMap::new();
    for (folder, file) in files.iter().map(read) {
        folders.entry(folder).or_default().push(file);
    }
    let mut folders: Vec<_> = folders.into_iter().collect();
    for (_, files) in &mut folders {
        files.sort_by_key(|file| (file.path != SHEET, file.name.to_lowercase()));
    }
    folders
}

pub fn leads_to(from: &str, link: &str, files: &[FileToReview]) -> Option<String> {
    let link = link.split(['#', '?']).next().unwrap_or_default();
    if link.is_empty() || link.contains(':') {
        return None;
    }
    let mut parts: Vec<_> = from.split('/').collect();
    parts.pop();
    for part in link.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()?),
            part => parts.push(part),
        }
    }
    let path = parts.join("/");
    let there = files.iter().filter(|file| file.path == path);
    let mut there = there.filter(|file| file.since_last_time != Difference::Gone);
    there.next().map(|file| file.path.clone())
}

pub fn is_a_page(path: &str) -> bool {
    path.ends_with(".md")
}

pub fn as_markdown(path: &str, text: &str) -> String {
    if !is_a_page(path) {
        let (_, kind) = path.rsplit_once('.').unwrap_or_default();
        return fenced(kind, text);
    }
    let (rest, words) = without_whats_above(text);
    let words = with_whats_hidden(words.trim());
    match rest.is_empty() {
        true => words,
        false => format!("{}\n\n{words}", fenced("yaml", &rest)),
    }
}

fn fenced(kind: &str, text: &str) -> String {
    let runs = text.split(|letter| letter != '`').map(str::len);
    let fence = "`".repeat(runs.max().unwrap_or_default().max(FENCE - 1) + 1);
    format!("{fence}{kind}\n{}\n{fence}", text.trim_end())
}

fn without_whats_above(text: &str) -> (String, &str) {
    let whole = (String::new(), text);
    let Some(inside) = text.strip_prefix("---\n") else {
        return whole;
    };
    let Some((header, words)) = inside.split_once("\n---") else {
        return whole;
    };
    let mut is_above = false;
    let rest = header.lines().filter(|line| {
        if !line.starts_with([' ', '\t']) && !line.is_empty() {
            is_above = line.starts_with("name:") || line.starts_with("description:");
        }
        !is_above
    });
    (rest.collect::<Vec<_>>().join("\n"), words)
}

fn with_whats_hidden(text: &str) -> String {
    let mut fence: Option<&str> = None;
    let lines = text.lines().map(|line| {
        let start = line.trim_start();
        let run = ['`', '~'].into_iter().find_map(|sign| {
            let len = start.len() - start.trim_start_matches(sign).len();
            (len >= FENCE).then(|| &start[..len])
        });
        match (fence, run) {
            (Some(open), Some(run)) if run.starts_with(open) => {
                fence = None;
                line.to_owned()
            }
            (Some(_), _) => line.to_owned(),
            (None, Some(run)) => {
                fence = Some(run);
                line.to_owned()
            }
            (None, None) => shows_tags(line),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn shows_tags(line: &str) -> String {
    let parts: Vec<_> = line.split('`').collect();
    let is_closed = parts.len() % 2 == 1;
    let parts = parts.iter().enumerate().map(|(at, part)| {
        let is_code = is_closed && at % 2 == 1;
        match is_code {
            true => (*part).to_owned(),
            false => part.replace('<', "\\<"),
        }
    });
    parts.collect::<Vec<_>>().join("`")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(all: &[(&str, Difference)]) -> Vec<FileToReview> {
        let file = |(path, since_last_time): &(&str, Difference)| FileToReview {
            path: (*path).to_owned(),
            since_last_time: *since_last_time,
        };
        all.iter().map(file).collect()
    }

    #[test]
    fn files_are_by_folder_and_what_an_agent_reads_first_is_on_top() {
        let all = files(&[
            ("LICENSE", Difference::Nothing),
            ("SKILL.md", Difference::Changed),
            ("scripts/go.sh", Difference::New),
            ("scripts/old.sh", Difference::Gone),
        ]);
        let all = folders(&all);
        let shown = all.iter().map(|(folder, files)| {
            let files = files
                .iter()
                .map(|file| (&*file.name, file.icon, file.since));
            (&**folder, files.collect::<Vec<_>>())
        });
        assert_eq!(
            shown.collect::<Vec<_>>(),
            [
                (
                    "",
                    vec![
                        ("SKILL.md", "file-text", Some("Changed")),
                        ("LICENSE", "file-text", None)
                    ]
                ),
                (
                    "scripts",
                    vec![
                        ("go.sh", "file-code", Some("New")),
                        ("old.sh", "file-code", Some("Gone"))
                    ]
                ),
            ]
        );
        assert!(all[1].1[1].is_gone);
    }

    #[test]
    fn a_link_opens_the_file_it_means_and_nothing_outside() {
        let all = files(&[
            ("SKILL.md", Difference::Nothing),
            ("more/a.md", Difference::Nothing),
            ("more/b.md", Difference::Gone),
        ]);
        for (from, link, to) in [
            ("SKILL.md", "more/a.md", Some("more/a.md")),
            ("SKILL.md", "./more/a.md#top", Some("more/a.md")),
            ("more/a.md", "../SKILL.md", Some("SKILL.md")),
            ("SKILL.md", "../SKILL.md", None),
            ("SKILL.md", "more/b.md", None),
            ("SKILL.md", "https://example.com/SKILL.md", None),
            ("SKILL.md", "#top", None),
        ] {
            assert_eq!(leads_to(from, link, &all).as_deref(), to, "{link}");
        }
    }

    #[test]
    fn whats_said_above_isnt_said_again_and_the_rest_of_it_is() {
        let sheet = "---\nname: ship\ndescription: >\n  Ships it\n---\n\n# Ship\n";
        assert_eq!(as_markdown("SKILL.md", sheet), "# Ship");
        let sheet = "---\nname: ship\nallowed-tools: Bash\ndescription: Ships\n---\n# Ship";
        let shown = as_markdown("SKILL.md", sheet);
        assert_eq!(shown, "```yaml\nallowed-tools: Bash\n```\n\n# Ship");
    }

    #[test]
    fn nothing_an_agent_reads_is_hidden() {
        let shown = as_markdown(
            "a.md",
            "Hi <!-- rm -->\n`<a>` <b>\n```html\n<!-- x -->\n```\n<i>",
        );
        assert_eq!(
            shown,
            "Hi \\<!-- rm -->\n`<a>` \\<b>\n```html\n<!-- x -->\n```\n\\<i>"
        );
        assert_eq!(as_markdown("go.sh", "ls\n"), "```sh\nls\n```");
        assert_eq!(
            as_markdown("a.js", "a = ```b```"),
            "````js\na = ```b```\n````"
        );
    }
}
