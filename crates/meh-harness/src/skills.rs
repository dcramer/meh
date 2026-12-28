pub mod frontmatter;

use crate::notes::noted;
use frontmatter::{About, about};
use meh_proto::{
    content::Block,
    skills::{Skill, named, short, spelled},
};
use rustix::fs::OFlags;
use serde_json::Value;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fmt::Display,
    fs::{File, Metadata, canonicalize, read_dir},
    io::Read as _,
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
    time::Duration,
};

pub const IN_A_PLUGIN: &str = "skills";
pub const BY_ITSELF: &str = ".agents/skills";
const SHEET: &str = "SKILL.md";
const MOST_LOOKED_AT: usize = 5_000;
const MOST_IN_A_PROJECT: usize = 500;
const LONGEST_NAME: usize = 64;
const LARGEST_SHEET: u64 = 1024 * 1024;
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);

pub async fn as_it_reads_them<'a, E: Display>(
    content: &'a [Block],
    all: impl Future<Output = Result<Vec<Skill>, E>>,
    spell: impl Fn(&str) -> String,
) -> Cow<'a, [Block]> {
    if !may_name_one(content) {
        return Cow::Borrowed(content);
    }
    let error = match tokio::time::timeout(ANSWERS_WITHIN, all).await {
        Ok(Ok(all)) => return Cow::Owned(spelled_in(content, &all, spell)),
        Ok(Err(error)) => error.to_string(),
        Err(_) => "it took too long".to_owned(),
    };
    tracing::warn!("exception.message" = %error, "couldn't ask the agent for its skills");
    Cow::Borrowed(content)
}

pub fn may_name_one(content: &[Block]) -> bool {
    content.iter().any(|block| match block {
        Block::Text { text } => noted(block).is_none() && !named(text).is_empty(),
        _ => false,
    })
}

pub fn spelled_in(content: &[Block], all: &[Skill], spell: impl Fn(&str) -> String) -> Vec<Block> {
    let each = content.iter().map(|block| match block {
        Block::Text { text } if noted(block).is_none() => Block::text(spelled(text, all, &spell)),
        other => other.clone(),
    });
    each.collect()
}

pub fn in_packs(packs: &[PathBuf]) -> Vec<Skill> {
    let mut all: Vec<_> = packs
        .iter()
        .filter_map(|pack| in_pack(pack))
        .flatten()
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

pub fn own_names(packs: &[PathBuf]) -> BTreeMap<String, String> {
    let all = packs.iter().filter_map(|pack| sheets(pack, BY_ITSELF));
    let named = all.flatten().map(|(name, its)| {
        let own = match its.name.is_empty() {
            true => short(&name).to_owned(),
            false => its.name,
        };
        (name, own)
    });
    named.collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InAProject {
    pub path: String,
    pub leads_to: PathBuf,
    pub name: String,
    pub about: String,
}

pub fn leads_inside(folder: &Path, path: &str) -> Option<PathBuf> {
    let place = canonicalize(folder.join(path)).ok()?;
    let inside = canonicalize(folder).ok()?;
    place.starts_with(inside).then_some(place)
}

pub fn in_a_project<'a>(
    folder: &Path,
    places: impl IntoIterator<Item = &'a str>,
) -> Vec<InAProject> {
    let (mut looked_in, mut folders, mut names) =
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut found = vec![];
    for place in places.into_iter().filter(|place| looked_in.insert(*place)) {
        let entries = leads_inside(folder, place).and_then(|it| read_dir(it).ok());
        let entries = entries.into_iter().flatten().flatten();
        let its = entries.filter_map(|entry| entry.file_name().into_string().ok());
        let mut its: Vec<_> = its.take(MOST_LOOKED_AT).collect();
        its.sort();
        for name in its {
            if found.len() == MOST_IN_A_PROJECT {
                break;
            }
            let place_of_its = leads_inside(folder, &format!("{place}/{name}/{SHEET}"));
            let is_first = |it: &PathBuf| it.is_file() && folders.insert(name.clone());
            let Some(leads_to) = place_of_its.filter(is_first) else {
                continue;
            };
            let Some(its) = sheet(&leads_to).map(|text| about(&text)) else {
                continue;
            };
            if let Some(called) = called(&name, &its).filter(|it| names.insert(it.clone())) {
                found.push(InAProject {
                    path: format!("{place}/{name}"),
                    leads_to,
                    name: called,
                    about: its.description,
                });
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

pub fn called(folder: &str, its: &About) -> Option<String> {
    let is_plain = |letter: char| letter.is_alphanumeric() || "-_.".contains(letter);
    let can_be_typed = |name: &&str| {
        let size = name.chars().count();
        (1..=LONGEST_NAME).contains(&size) && !name.starts_with('.') && name.chars().all(is_plain)
    };
    let names = [its.name.as_str(), folder];
    names.into_iter().find(can_be_typed).map(str::to_owned)
}

fn sheet(path: &Path) -> Option<String> {
    let never_waits = OFlags::NONBLOCK.bits().cast_signed();
    let mut opens = File::options();
    let file = opens.read(true).custom_flags(never_waits).open(path).ok()?;
    file.metadata().ok().filter(Metadata::is_file)?;
    let mut text = String::new();
    let size = file.take(LARGEST_SHEET + 1).read_to_string(&mut text);
    (size.ok()? as u64 <= LARGEST_SHEET).then_some(text)
}

fn in_pack(pack: &Path) -> Option<Vec<Skill>> {
    let skills = sheets(pack, IN_A_PLUGIN)?.into_iter();
    let skills = skills.map(|(name, its)| Skill {
        name,
        about: its.description,
        ..Skill::default()
    });
    Some(skills.collect())
}

fn sheets(pack: &Path, root: &str) -> Option<Vec<(String, About)>> {
    let manifest = std::fs::read(pack.join("plugin.json")).ok()?;
    let manifest: Value = serde_json::from_slice(&manifest).ok()?;
    let of = manifest["name"].as_str()?;
    let folders = std::fs::read_dir(pack.join(root)).ok()?.flatten();
    let sheets = folders.filter_map(|folder| {
        let text = sheet(&folder.path().join(SHEET))?;
        let name = format!("{of}:{}", folder.file_name().to_str()?);
        Some((name, about(&text)))
    });
    Some(sheets.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::note;

    fn ship() -> Vec<Skill> {
        vec![Skill {
            name: "acme-skills:ship".to_owned(),
            about: String::new(),
            ..Skill::default()
        }]
    }

    async fn read(
        text: &str,
        all: impl Future<Output = Result<Vec<Skill>, &'static str>>,
    ) -> String {
        let content = [Block::text(text)];
        let read = as_it_reads_them(&content, all, |name| format!("${name}")).await;
        match &read[..] {
            [Block::Text { text }] => text.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_message_goes_as_it_is_when_the_agent_cant_say_which_skills_it_has() {
        let said = "Fix it, then /ship";
        let read_it = read(said, async { Ok(ship()) }).await;
        assert_eq!(read_it, "Fix it, then $acme-skills:ship");
        assert_eq!(read(said, async { Err("no such method") }).await, said);
        assert_eq!(read(said, std::future::pending()).await, said);
    }

    #[tokio::test]
    async fn what_meh_notes_itself_stays_as_it_is() {
        let content = [note("It failed in /ship"), Block::text("/ship it")];
        let all = async { Ok::<_, String>(ship()) };
        let read = as_it_reads_them(&content, all, |name| format!("/{name}")).await;
        let expected = [content[0].clone(), Block::text("/acme-skills:ship it")];
        assert_eq!(*read, expected);
    }

    #[tokio::test]
    async fn an_agent_is_only_asked_when_a_message_may_name_one() {
        let never = async { panic!("it was asked") };
        assert_eq!(
            read("Fix and/or test it", never).await,
            "Fix and/or test it"
        );
    }

    #[test]
    fn a_projects_skills_are_those_in_it_and_the_first_of_a_name() {
        let dir = meh_testing::TestDir::new();
        let project = dir.join("project");
        let has = |at: &Path, sheet: &str| {
            std::fs::create_dir_all(at).unwrap();
            std::fs::write(at.join(SHEET), sheet).unwrap();
        };
        let its_own = project.join(".claude/skills");
        let shared = project.join(BY_ITSELF);
        has(&its_own.join("ship"), "---\ndescription: Its own\n---\n");
        has(&shared.join("ship"), "---\nname: hidden\n---\n");
        has(&shared.join("folder"), "---\nname: called\n---\n");
        has(&shared.join("odd"), "---\nname: not a name\n---\n");
        has(&shared.join("not one either"), "---\nname: ..\n---\n");
        let too_large = "a".repeat(LARGEST_SHEET as usize + 1);
        has(&its_own.join("large"), &too_large);
        has(
            &shared.join("large"),
            "---\nname: behind-a-large-one\n---\n",
        );
        std::fs::create_dir_all(shared.join("waits")).unwrap();
        let waits = shared.join("waits").join(SHEET);
        let made = std::process::Command::new("mkfifo").arg(waits).status();
        assert!(made.unwrap().success());
        has(&dir.join("elsewhere"), "Not in the project.");
        std::os::unix::fs::symlink(dir.join("elsewhere"), shared.join("away")).unwrap();
        std::fs::create_dir_all(shared.join("not-one")).unwrap();
        let listed = |places: &[&str]| {
            let all = in_a_project(&project, places.iter().copied()).into_iter();
            all.map(|its| (its.path, its.name, its.about))
                .collect::<Vec<_>>()
        };
        let its = |path: &str, name: &str, about: &str| {
            (path.to_owned(), name.to_owned(), about.to_owned())
        };
        let [called, odd] = [
            its(".agents/skills/folder", "called", ""),
            its(".agents/skills/odd", "odd", ""),
        ];
        let own = its(".claude/skills/ship", "ship", "Its own");
        assert_eq!(
            listed(&[".claude/skills", BY_ITSELF]),
            [called.clone(), odd.clone(), own]
        );
        let ship = its(".agents/skills/ship", "hidden", "");
        let large = its(".agents/skills/large", "behind-a-large-one", "");
        assert_eq!(
            listed(&[BY_ITSELF, "../elsewhere"]),
            [large, called, ship, odd]
        );
        std::fs::remove_dir_all(&shared).unwrap();
        std::os::unix::fs::symlink(&*dir, &shared).unwrap();
        assert!(
            listed(&[BY_ITSELF]).is_empty(),
            "it leads out of the project"
        );
    }

    #[test]
    fn a_folder_meh_laid_out_says_which_skills_it_has() {
        let pack = meh_testing::TestDir::new();
        for skill in ["test", "ship"] {
            let folder = pack.join("skills").join(skill);
            std::fs::create_dir_all(&folder).unwrap();
            let sheet = format!("---\nname: {skill}\ndescription: To {skill}\n---\n");
            std::fs::write(folder.join("SKILL.md"), sheet).unwrap();
        }
        std::fs::write(pack.join("plugin.json"), r#"{"name": "acme-skills"}"#).unwrap();
        let skill = |name: &str, about: &str| Skill {
            name: name.to_owned(),
            about: about.to_owned(),
            ..Skill::default()
        };
        let expected = [
            skill("acme-skills:ship", "To ship"),
            skill("acme-skills:test", "To test"),
        ];
        let packs = [pack.clone(), "/not/there".into()];
        assert_eq!(in_packs(&packs), expected);
    }
}
