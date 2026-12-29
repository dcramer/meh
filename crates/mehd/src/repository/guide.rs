use super::{
    SKILL,
    for_agents::{agents_folders, is_instructions},
};
use crate::{
    adapter::skills::{BY_ITSELF, InAProject, called, in_a_project, leads_inside},
    harness::on_device,
};
use meh_daemon_common::{
    formatting::truncate,
    packs::{NOT_TEXT, as_shown, as_text, frontmatter::whole, stays_inside},
};
use meh_link::api::{
    connector_skills::{FileToReview, SkillToReview},
    project_guide::{GuideSkill, Instructions},
};
use meh_proto::profile::Harness;
use std::{
    collections::BTreeSet,
    fs::{File, read_dir},
    io::Read as _,
    path::{Path, PathBuf},
};

const SKILLS: &str = "skills";
const MOST_LOOKED_AT: usize = 5_000;
const MOST_INSTRUCTIONS: usize = 50;
const MOST_FILES: usize = 500;
const MOST_HEADINGS: usize = 12;
const LONGEST_HEADING: usize = 60;
const LARGEST_FILE: u64 = 1024 * 1024;
const NOT_THERE: &str = "the repository doesn't have that any more";
const TOO_LARGE: &str = "it's too large to show";

#[derive(Debug, Default)]
pub struct Guide {
    pub instructions: Vec<Instructions>,
    pub skills: Vec<GuideSkill>,
}

pub fn guide(folder: &Path, is_all_for_agents: bool) -> Guide {
    Guide {
        instructions: instructions(folder, is_all_for_agents),
        skills: skills(folder),
    }
}

fn instructions(folder: &Path, is_all_for_agents: bool) -> Vec<Instructions> {
    let mut paths = files_in(folder, is_all_for_agents, MOST_LOOKED_AT);
    paths.retain(|path| is_instructions(path.as_bytes()) && !is_in_a_skill(folder, path));
    paths.sort_by_key(|path| (path.matches('/').count(), path.clone()));
    let mut known = BTreeSet::new();
    let mut texts = vec![];
    for path in paths {
        let is_new = place(folder, &path).is_some_and(|place| known.insert(place));
        if let Some(text) = text(folder, &path).ok().filter(|_| is_new) {
            texts.push((path, text));
        }
    }
    let all: BTreeSet<_> = texts.iter().map(|(path, _)| path.clone()).collect();
    let only_leads_to_another = |path: &str, text: &str| {
        let to = text.trim().strip_prefix('@');
        let beside = to.map(|to| match path.rsplit_once('/') {
            Some((folder, _)) => format!("{folder}/{to}"),
            None => to.to_owned(),
        });
        beside.is_some_and(|to| to != path && all.contains(&to))
    };
    let its = texts
        .iter()
        .filter(|(path, text)| !only_leads_to_another(path, text));
    let its = its.map(|(path, text)| Instructions {
        path: path.clone(),
        headings: headings(text),
    });
    its.take(MOST_INSTRUCTIONS).collect()
}

fn is_in_a_skill(folder: &Path, path: &str) -> bool {
    let within = Path::new(path).ancestors().skip(1);
    let mut within = within.filter(|it| !it.as_os_str().is_empty());
    within.any(|it| folder.join(it).join(SKILL).is_file())
}

fn skills(folder: &Path) -> Vec<GuideSkill> {
    let places: Vec<_> = agents_folders()
        .map(|of| format!("{of}/{SKILLS}"))
        .collect();
    let all = in_a_project(folder, places.iter().map(String::as_str));
    all.into_iter()
        .map(
            |InAProject {
                 path, name, about, ..
             }| GuideSkill { path, name, about },
        )
        .collect()
}

pub fn skills_for(agent: Harness, folder: &Path) -> Vec<InAProject> {
    let agent = on_device(agent);
    let of_its_own = agent.folder_in_a_project();
    let of_its_own = of_its_own.map(|of| format!("{of}/{SKILLS}"));
    let places = [agent.skills_in_a_project()].into_iter();
    let places = places.chain(of_its_own.as_deref()).chain([BY_ITSELF]);
    in_a_project(folder, places)
}

pub fn part(folder: &Path, sum: String, path: &str) -> Result<SkillToReview, String> {
    let name = path.rsplit('/').next().unwrap_or(path).to_owned();
    if is_instructions(path.as_bytes()) {
        let sheet = as_shown(&text(folder, path)?);
        return Ok(SkillToReview {
            name: path.to_owned(),
            sum,
            sheet,
            files: vec![FileToReview {
                path: name,
                ..FileToReview::default()
            }],
            ..SkillToReview::default()
        });
    }
    let sheet = text(folder, &format!("{}/{SKILL}", a_skill(path)?))?;
    let skill = place(folder, path).ok_or(NOT_THERE)?;
    let mut files = files_in(&skill, true, MOST_FILES);
    files.sort();
    let files = files.into_iter().map(|path| FileToReview {
        path,
        ..FileToReview::default()
    });
    let its = whole(&sheet);
    Ok(SkillToReview {
        name: called(&name, &its).unwrap_or(name),
        about: its.description,
        sum,
        files: files.collect(),
        sheet: as_shown(&sheet),
    })
}

pub fn file(folder: &Path, path: &str, file: &str) -> Result<String, String> {
    if !stays_inside(file) {
        return Err(NOT_THERE.to_owned());
    }
    let its = format!("{}/{file}", a_skill(path)?);
    Ok(as_shown(&text(folder, &its)?))
}

fn a_skill(path: &str) -> Result<&str, String> {
    let is_one = agents_folders().any(|of| {
        let name = path.strip_prefix(of).and_then(|it| it.strip_prefix('/'));
        let name = name.and_then(|it| it.strip_prefix(SKILLS)?.strip_prefix('/'));
        name.is_some_and(|name| stays_inside(name) && !name.contains('/'))
    });
    is_one.then_some(path).ok_or_else(|| NOT_THERE.to_owned())
}

fn place(folder: &Path, path: &str) -> Option<PathBuf> {
    stays_inside(path).then(|| leads_inside(folder, path))?
}

fn text(folder: &Path, path: &str) -> Result<String, String> {
    let place = place(folder, path).filter(|place| place.is_file());
    let file = File::open(place.ok_or(NOT_THERE)?).map_err(|_| NOT_THERE)?;
    let mut content = vec![];
    let read = file.take(LARGEST_FILE + 1).read_to_end(&mut content);
    read.map_err(|_| NOT_TEXT)?;
    if content.len() as u64 > LARGEST_FILE {
        return Err(TOO_LARGE.to_owned());
    }
    as_text(content)
}

fn files_in(folder: &Path, goes_deep: bool, most: usize) -> Vec<String> {
    let mut files = vec![];
    let mut folders = vec![String::new()];
    let mut left = MOST_LOOKED_AT;
    while let Some(within) = folders.pop() {
        let Ok(entries) = read_dir(folder.join(&within)) else {
            continue;
        };
        for entry in entries.flatten() {
            if left == 0 || files.len() == most {
                return files;
            }
            left -= 1;
            let (Ok(name), Ok(is)) = (entry.file_name().into_string(), entry.file_type()) else {
                continue;
            };
            let path = match within.is_empty() {
                true => name,
                false => format!("{within}/{name}"),
            };
            if is.is_dir() && goes_deep {
                folders.push(path);
            } else if !is.is_dir() && folder.join(&path).is_file() {
                files.push(path);
            }
        }
    }
    files
}

fn headings(text: &str) -> Vec<String> {
    let mut is_code = false;
    let mut all = vec![];
    for line in text.lines() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            is_code = !is_code;
        }
        let level = line.len() - line.trim_start_matches('#').len();
        let words = line[level..].trim().trim_end_matches('#').trim_end();
        if !is_code && line[level..].starts_with(' ') && !words.is_empty() {
            all.push((level, words));
        }
    }
    let at = |level: usize| all.iter().filter(move |(its, _)| *its == level);
    let level = [2, 1, 3].into_iter().find(|level| at(*level).count() > 0);
    let its = level.into_iter().flat_map(at).take(MOST_HEADINGS);
    its.map(|(_, words)| truncate(words, LONGEST_HEADING))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{create_dir_all, write},
        os::unix::fs::symlink,
    };

    fn put(folder: &Path, path: &str, text: &str) {
        let path = folder.join(path);
        create_dir_all(path.parent().unwrap()).unwrap();
        write(path, text).unwrap();
    }

    fn a_repository() -> meh_testing::TestDir {
        let folder = meh_testing::TestDir::new();
        let text = "# Api\n\n## Commands\n```sh\n## not one\n```\n### More\n## Ask first ##\n";
        put(&folder, "AGENTS.md", text);
        put(&folder, "CLAUDE.md", "@AGENTS.md\n");
        put(&folder, "web/CLAUDE.md", "# Only this\n");
        symlink("CLAUDE.md", folder.join("web/AGENTS.md")).unwrap();
        let sheet = "---\nname: ship\ndescription: Ships it.\n---\n# Ship\n";
        put(&folder, ".agents/skills/ship/SKILL.md", sheet);
        put(&folder, ".agents/skills/ship/scripts/go.sh", "ls\n");
        put(&folder, ".agents/skills/ship/docs/AGENTS.md", "# Its own\n");
        put(&folder, ".agents/skills/not-one/readme.md", "");
        create_dir_all(folder.join(".claude")).unwrap();
        symlink("../.agents/skills", folder.join(".claude/skills")).unwrap();
        folder
    }

    #[test]
    fn each_thing_agents_read_is_listed_once() {
        let folder = a_repository();
        let guide = guide(&folder, true);
        let its = guide.instructions.iter();
        let its: Vec<_> = its.map(|its| (&*its.path, its.headings.clone())).collect();
        assert_eq!(
            its,
            [
                (
                    "AGENTS.md",
                    vec!["Commands".to_owned(), "Ask first".to_owned()]
                ),
                ("web/AGENTS.md", vec!["Only this".to_owned()]),
            ]
        );
        let ship = GuideSkill {
            path: ".agents/skills/ship".to_owned(),
            name: "ship".to_owned(),
            about: "Ships it.".to_owned(),
        };
        assert_eq!(guide.skills, [ship]);
    }

    #[test]
    fn an_agent_has_the_shared_ones_and_those_in_its_own_folder() {
        let folder = a_repository();
        std::fs::remove_file(folder.join(".claude/skills")).unwrap();
        for of in [".claude", ".codex"] {
            let sheet = format!("---\ndescription: In {of}.\n---\n");
            put(&folder, &format!("{of}/skills/look/SKILL.md"), &sheet);
        }
        let has = |agent| {
            let all = skills_for(agent, &folder).into_iter();
            all.map(|its| format!("{}: {}", its.name, its.about))
                .collect::<Vec<_>>()
        };
        let ship = "ship: Ships it.";
        assert_eq!(has(Harness::ClaudeCode), ["look: In .claude.", ship]);
        assert_eq!(has(Harness::Codex), ["look: In .codex.", ship]);
        assert_eq!(has(Harness::Antigravity), [ship]);
    }

    #[test]
    fn a_plain_folder_isnt_looked_through() {
        let folder = a_repository();
        let guide = guide(&folder, false);
        assert_eq!(guide.instructions.len(), 1);
        assert_eq!(guide.skills.len(), 1);
    }

    #[test]
    fn whats_listed_can_be_read_and_nothing_else() {
        let folder = a_repository();
        let secret = meh_testing::TestDir::new();
        put(&secret, "key", "secret");
        put(&folder, "key", "secret");
        let ship = ".agents/skills/ship";
        symlink(secret.join("key"), folder.join(ship).join("out")).unwrap();
        let its = part(&folder, "sum".to_owned(), ship).unwrap();
        assert_eq!((&*its.name, &*its.about), ("ship", "Ships it."));
        assert!(its.files.iter().any(|file| file.path == "scripts/go.sh"));
        assert_eq!(file(&folder, ship, "scripts/go.sh").unwrap(), "ls\n");
        let its = part(&folder, "sum".to_owned(), "AGENTS.md").unwrap();
        assert_eq!(its.files.len(), 1);
        assert!(its.sheet.starts_with("# Api"));
        for (skill, path) in [
            (ship, "out"),
            (ship, "../../../key"),
            (".agents/skills/..", "key"),
            (".", "key"),
        ] {
            assert!(file(&folder, skill, path).is_err(), "{skill} {path}");
        }
        assert!(part(&folder, "sum".to_owned(), "key").is_err());
    }
}
