pub mod about;

use crate::notes::noted;
use about::{About, about};
use meh_proto::{
    content::Block,
    skills::{Skill, named, short, spelled},
};
use serde_json::Value;
use std::{
    borrow::Cow,
    collections::BTreeMap,
    fmt::Display,
    path::{Path, PathBuf},
    time::Duration,
};

pub const IN_A_PLUGIN: &str = "skills";
pub const BY_ITSELF: &str = ".agents/skills";
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);

pub async fn as_it_reads_them<'a, E: Display>(
    content: &'a [Block],
    all: impl Future<Output = Result<Vec<Skill>, E>>,
    spell: impl Fn(&str) -> String,
) -> Cow<'a, [Block]> {
    let names_one = |block: &Block| match block {
        Block::Text { text } => noted(block).is_none() && !named(text).is_empty(),
        _ => false,
    };
    if !content.iter().any(names_one) {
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
        let sheet = std::fs::read_to_string(folder.path().join("SKILL.md")).ok()?;
        let name = format!("{of}:{}", folder.file_name().to_str()?);
        Some((name, about(&sheet)))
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
    fn a_folder_meh_laid_out_says_which_skills_it_has() {
        let pack = meh_testing::Folder::new();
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
