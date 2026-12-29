use super::{Source, source};
use crate::{
    formatting::bytes,
    link::Link,
    prompts::{edit_file, edit_skill},
};
use markdown::{ParseOptions, mdast::Node, to_mdast};
use meh_link::{
    api::{
        Index,
        connector_skills::{Difference, FileToReview, NotShown, SkillFile, SkillToReview},
        permissions::{ReadRequestedSkill, ReadRequestedSkillFile},
        project_guide::{GetGuideFile, GetGuidePart},
        skill_sources::{ReadSkill, ReadSkillFile, SetSkills},
    },
    client::ClientError,
    shared::SkillOrigin,
    text_sanitize,
};
use meh_proto::id::{PermissionId, ProjectId};
use std::{collections::BTreeMap, panic::catch_unwind, pin::Pin};

pub const SHEET: &str = "SKILL.md";
const FENCE: usize = 3;
const NOT_TEXT: &str = "Not text";
const TOO_LONG: &str = "Too long";
const NOT_CHECKED: &str = "Not checked";
const HIDDEN_CHARACTERS: &str = "Hidden characters";

type Asked<T> = Pin<Box<dyn Future<Output = Result<T, ClientError>> + Send>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Which {
    Shared {
        from: SkillOrigin,
        id: String,
        name: String,
    },
    Project {
        project: ProjectId,
        sum: String,
        path: String,
        name: String,
    },
    Requested {
        permission: PermissionId,
        id: String,
        sum: String,
        name: String,
    },
}

impl Which {
    pub fn name(&self) -> &str {
        let (Self::Shared { name, .. } | Self::Project { name, .. } | Self::Requested { name, .. }) =
            self;
        name
    }

    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Project { path, name, .. } => Some(&**path).filter(|path| path != name),
            Self::Shared { .. } | Self::Requested { .. } => None,
        }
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

    pub fn key(&self) -> String {
        match self {
            Self::Shared { from, id, .. } => format!("{from}:{id}"),
            Self::Project { project, path, .. } => format!("{project}:{path}"),
            Self::Requested { permission, id, .. } => format!("{permission}:{id}"),
        }
    }

    pub fn approves(&self, sum: String) -> Option<SetSkills> {
        let Self::Shared { from, id, .. } = self else {
            return None;
        };
        Some(SetSkills {
            from: from.clone(),
            yes: [(id.clone(), sum)].into(),
            off: [].into(),
        })
    }

    pub fn listed(&self, index: &Index) -> Option<(Source, &str)> {
        let Self::Shared { from, id, .. } = self else {
            return None;
        };
        let its = source(index, from)?;
        its.is.skill(id)?;
        Some((its, id))
    }

    pub fn reads(&self, link: &Link) -> Asked<SkillToReview> {
        match self {
            Self::Shared { from, id, .. } => Box::pin(link.ask(ReadSkill {
                from: from.clone(),
                id: id.clone(),
            })),
            Self::Project {
                project, sum, path, ..
            } => Box::pin(link.ask(GetGuidePart {
                project: *project,
                sum: sum.clone(),
                path: path.clone(),
            })),
            Self::Requested {
                permission,
                id,
                sum,
                ..
            } => Box::pin(link.ask(ReadRequestedSkill {
                permission: *permission,
                id: id.clone(),
                sum: sum.clone(),
            })),
        }
    }

    pub fn reads_file(&self, link: &Link, sum: &str, path: &str) -> Asked<SkillFile> {
        let (sum, path) = (sum.to_owned(), path.to_owned());
        match self {
            Self::Shared { from, id, .. } => Box::pin(link.ask(ReadSkillFile {
                from: from.clone(),
                id: id.clone(),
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
            Self::Requested { permission, id, .. } => Box::pin(link.ask(ReadRequestedSkillFile {
                permission: *permission,
                id: id.clone(),
                sum,
                path,
            })),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub shown_path: String,
    pub name: String,
    pub icon: &'static str,
    pub since: Option<&'static str>,
    pub notes: Vec<&'static str>,
    pub has_hidden: bool,
    pub is_gone: bool,
}

pub type Folder = (String, Vec<File>);

pub fn since(file: &FileToReview) -> Option<&'static str> {
    match file.since_last_time {
        Difference::Changed => Some("Changed"),
        Difference::New => Some("New"),
        Difference::Gone => Some("Gone"),
        Difference::Nothing => None,
    }
}

pub fn shown_path(path: &str) -> String {
    text_sanitize::marked(path).text.replace('\n', "[U+000A]")
}

fn has_hidden_name(path: &str) -> bool {
    path.contains('\n') || text_sanitize::marked(path).hidden_characters > 0
}

fn has_hidden(file: &FileToReview) -> bool {
    file.not_shown.hidden_characters > 0 || has_hidden_name(&file.path)
}

pub fn notes(file: &FileToReview) -> Vec<&'static str> {
    let its = &file.not_shown;
    let all = [
        (has_hidden(file), HIDDEN_CHARACTERS),
        (its.is_binary, NOT_TEXT),
        (its.cut_bytes > 0, TOO_LONG),
        (its.is_unchecked, NOT_CHECKED),
    ];
    let all = all.into_iter().filter(|(is_so, _)| *is_so);
    all.map(|(_, words)| words).collect()
}

pub fn sheet_path(files: &[FileToReview]) -> &str {
    let is_there = files.iter().any(|file| file.path == SHEET);
    let first = files.first().filter(|_| !is_there);
    first.map_or(SHEET, |file| &file.path)
}

pub fn notices(path: &str, not_shown: &NotShown) -> Vec<String> {
    let is_named_so = has_hidden_name(path);
    let path = shown_path(path);
    let named = is_named_so.then(|| format!("The name {path} has characters you can't see."));
    let NotShown {
        hidden_characters: hidden,
        marked_characters: marked,
        cut_bytes,
        ..
    } = *not_shown;
    let has = match hidden {
        1 => format!("{path} has a character you can't see."),
        _ => format!("{path} has {hidden} characters you can't see."),
    };
    let marks = match (hidden, marked) {
        (1, 1) => "It's marked where it is.".to_owned(),
        (1, 0) => "It can't be marked here.".to_owned(),
        (_, 0) => "They can't be marked here.".to_owned(),
        _ if hidden == marked => "They're marked where they are.".to_owned(),
        _ => format!("Only {marked} can be marked here."),
    };
    let hides = (hidden > 0).then(|| format!("{has} {marks}"));
    let is_cut = (cut_bytes > 0).then(|| {
        let left = bytes(cut_bytes);
        format!("{path} is too long to show. The last {left} isn't here, but agents get it too.")
    });
    let all = [named, hides, is_cut];
    all.into_iter().flatten().collect()
}

fn read(file: &FileToReview) -> (String, File) {
    let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
    let is_words = name.ends_with(".md") || name.ends_with(".txt") || !name.contains('.');
    let its = File {
        path: file.path.clone(),
        shown_path: shown_path(&file.path),
        name: shown_path(name),
        icon: if is_words { "file-text" } else { "file-code" },
        since: since(file),
        notes: notes(file),
        has_hidden: has_hidden(file),
        is_gone: file.since_last_time == Difference::Gone,
    };
    (folder.to_owned(), its)
}

pub fn folders(files: &[FileToReview]) -> Vec<Folder> {
    let mut folders: BTreeMap<String, Vec<File>> = BTreeMap::new();
    for (folder, file) in files.iter().map(read) {
        folders.entry(folder).or_default().push(file);
    }
    let folders = folders.into_iter();
    let mut folders: Vec<_> = folders
        .map(|(folder, files)| (shown_path(&folder), files))
        .collect();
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

pub fn as_markdown(path: &str, text: &str, above: [&str; 2], has_hidden: bool) -> String {
    if !is_a_page(path) {
        let (_, kind) = path.rsplit_once('.').unwrap_or_default();
        return fenced(kind, text);
    }
    if has_hidden {
        return fenced("", text);
    }
    let (rest, words) = without_whats_above(text, above);
    let words = words.trim();
    let shown = with_whats_hidden(words);
    let words = match hides_some(&shown, true) {
        true => fenced("", words),
        false => shown,
    };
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

fn without_whats_above<'a>(text: &'a str, above: [&str; 2]) -> (String, &'a str) {
    let whole = (String::new(), text);
    let Some(inside) = text.strip_prefix("---\n") else {
        return whole;
    };
    let Some((header, words)) = inside.split_once("\n---") else {
        return whole;
    };
    let mut entries: Vec<String> = vec![];
    for line in header.lines() {
        match entries.last_mut() {
            Some(entry) if line.is_empty() || line.starts_with([' ', '\t']) => {
                entry.push('\n');
                entry.push_str(line);
            }
            _ => entries.push(line.to_owned()),
        }
    }
    entries.retain(|entry| {
        let mut keys = ["name:", "description:"].into_iter().zip(above);
        !keys.any(|(key, above)| {
            let said = entry.strip_prefix(key);
            said.is_some_and(|said| without_spelling(said) == without_spelling(above))
        })
    });
    (entries.join("\n"), words)
}

fn without_spelling(said: &str) -> String {
    let is_spelling = |letter: char| letter.is_whitespace() || "\"'\\>|+-".contains(letter);
    said.chars()
        .filter(|letter| !is_spelling(*letter))
        .collect()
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
            (None, None) => shown_as_written(line),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn shown_as_written(line: &str) -> String {
    let parts: Vec<_> = line.split('`').collect();
    let is_closed = parts.len() % 2 == 1;
    let may_define = line.starts_with('[');
    let parts = parts.iter().enumerate().map(|(at, part)| {
        let is_code = is_closed && at % 2 == 1;
        match is_code {
            true => (*part).to_owned(),
            false if may_define => part.replace('<', "\\<").replace("]:", "]\\:"),
            false => part.replace('<', "\\<"),
        }
    });
    parts.collect::<Vec<_>>().join("`")
}

fn hides_some(text: &str, has_math: bool) -> bool {
    let read = catch_unwind(|| {
        let mut options = ParseOptions::gfm();
        options.constructs.math_flow = has_math;
        options.constructs.math_text = has_math;
        to_mdast(text, &options)
    });
    !matches!(read, Ok(Ok(page)) if !is_partly_hidden(&page, text))
}

fn is_partly_hidden(node: &Node, text: &str) -> bool {
    match node {
        Node::Html(_) | Node::Definition(_) | Node::FootnoteDefinition(_) | Node::Image(_) => true,
        Node::Code(code) => code.meta.is_some(),
        Node::Math(math) => math.meta.is_some(),
        Node::Link(link) if link.title.is_some() || !says_something(node) => true,
        Node::InlineMath(math) => {
            let at = math.position.as_ref();
            let its = at.and_then(|at| text.get(at.start.offset..at.end.offset));
            its.is_none_or(|its| hides_some(its, false))
        }
        _ => {
            let mut inside = node.children().into_iter().flatten();
            inside.any(|node| is_partly_hidden(node, text))
        }
    }
}

fn says_something(node: &Node) -> bool {
    node.to_string().contains(char::is_alphanumeric)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(all: &[(&str, Difference)]) -> Vec<FileToReview> {
        let file = |(path, since_last_time): &(&str, Difference)| FileToReview {
            path: (*path).to_owned(),
            since_last_time: *since_last_time,
            ..FileToReview::default()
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
        let above = ["ship", "Ships it"];
        assert_eq!(as_markdown("SKILL.md", sheet, above, false), "# Ship");
        let sheet =
            "---\nname: ship\nallowed-tools: Bash\ndescription: \"Ships \\\"it\\\"\"\n---\n# Ship";
        let shown = as_markdown("SKILL.md", sheet, ["ship", "Ships \"it\""], false);
        assert_eq!(shown, "```yaml\nallowed-tools: Bash\n```\n\n# Ship");
    }

    #[test]
    fn what_isnt_all_said_above_is_shown_as_its_written() {
        for (header, shown) in [
            ("description: Ships it # rm", "description: Ships it # rm"),
            ("description: rm\ndescription: Ships it", "description: rm"),
            ("name: Ship it", "name: Ship it"),
            ("name: ship\n  rm", "name: ship\n  rm"),
            (
                "description: > # rm\n  Ships it",
                "description: > # rm\n  Ships it",
            ),
            (
                "description: Ships it # \u{1f525}",
                "description: Ships it # \u{1f525}",
            ),
        ] {
            let sheet = format!("---\n{header}\n---\n# Ship");
            let shown = format!("```yaml\n{shown}\n```\n\n# Ship");
            let above = ["ship", "Ships it"];
            assert_eq!(as_markdown("SKILL.md", &sheet, above, false), shown);
        }
    }

    #[test]
    fn nothing_an_agent_reads_is_hidden() {
        let as_markdown = |path, text| as_markdown(path, text, ["", ""], false);
        let shown = as_markdown(
            "a.md",
            "Hi <!-- rm -->\n`<a>` <b>\n```html\n<!-- x -->\n```\n<i>",
        );
        assert_eq!(
            shown,
            "Hi \\<!-- rm -->\n`<a>` \\<b>\n```html\n<!-- x -->\n```\n\\<i>"
        );
        assert_eq!(as_markdown("go.sh", "ls\n"), "```sh\nls\n```");
        let shown = as_markdown("a.md", "Hi\n\n[//]: # (rm)\n[^1]: `[a]: b`");
        assert_eq!(shown, "Hi\n\n[//]\\: # (rm)\n[^1]\\: `[a]: b`");
        for hidden in [
            "[`a]: rm`",
            "\\`<!-- rm -->\\`",
            "\\<!-- rm -->",
            "```\na\n```x\n```\n<!-- rm -->",
            "- ```\n  a\n  ```\n\n<!-- rm -->",
            "$ \\<!-- rm --> $",
            "``` sh rm\nls\n```",
            "[a](b 'rm')",
            "![rm](b)",
            "Read [](rm)",
            "[**\u{200b}**](rm)",
            "[![a](b)](rm)",
            "Hi\n\n [a]: rm",
        ] {
            assert_eq!(as_markdown("a.md", hidden), fenced("", hidden));
        }
        for shown in [
            "# Hi\n\n- a\n  ```sh\n  cat <<A\n  ```\n- [x] ~b~",
            "It's $5 or $10, **see** [this](a.md) and https://example.com",
            "| a | b |\n| - | - |\n| `<c>` | [d] |",
            "Hi\n\n    b[1]: c\n\n`a\nb[1]: c` and [`b`](c)",
        ] {
            assert_eq!(as_markdown("a.md", shown), shown);
        }
        assert_eq!(
            as_markdown("a.js", "a = ```b```"),
            "````js\na = ```b```\n````"
        );
    }

    #[test]
    fn a_file_with_hidden_characters_is_shown_as_its_written() {
        let sheet = "---\nname: ship\n---\n[U+200B](https://example.com) **now**";
        let as_markdown = |path| as_markdown(path, sheet, ["ship", ""], true);
        assert_eq!(as_markdown("SKILL.md"), fenced("", sheet));
        assert_eq!(as_markdown("more/a.md"), fenced("", sheet));
        assert_eq!(as_markdown("go.sh"), fenced("sh", sheet));
    }

    #[test]
    fn what_a_file_cant_show_is_said_beside_it_and_above_it() {
        let file = |path: &str, not_shown| FileToReview {
            path: path.to_owned(),
            not_shown,
            ..FileToReview::default()
        };
        let binary = NotShown {
            is_binary: true,
            ..NotShown::default()
        };
        let hides = |hidden_characters, marked_characters, cut_bytes| NotShown {
            hidden_characters,
            marked_characters,
            cut_bytes,
            ..NotShown::default()
        };
        assert!(notes(&file("a.md", NotShown::default())).is_empty());
        assert_eq!(notes(&file("a.png", binary)), ["Not text"]);
        assert_eq!(notes(&file("a.md", hides(0, 0, 1))), ["Too long"]);
        let unchecked = NotShown {
            is_unchecked: true,
            ..NotShown::default()
        };
        assert_eq!(notes(&file("a.md", unchecked)), ["Not checked"]);
        assert_eq!(notes(&file("at 10\u{202f}AM.png", binary)), ["Not text"]);
        let both = file("a\u{200b}.png", binary);
        assert_eq!(notes(&both), ["Hidden characters", "Not text"]);
        assert_eq!(notes(&file("a.md", hides(1, 1, 0))), ["Hidden characters"]);
        let odd = file("a\u{200b}/b\n.md", NotShown::default());
        assert_eq!(notes(&odd), ["Hidden characters"]);
        let named = notices(&odd.path, &NotShown::default());
        let says = "The name a[U+200B]/b[U+000A].md has characters you can't see.";
        assert_eq!(named, [says]);
        assert_eq!(sheet_path(std::slice::from_ref(&odd)), odd.path);
        assert_eq!(sheet_path(&[odd.clone(), file(SHEET, binary)]), SHEET);
        assert_eq!(sheet_path(&[]), SHEET);
        let (folder, files) = folders(&[odd]).remove(0);
        assert_eq!((&*folder, &*files[0].name), ("a[U+200B]", "b[U+000A].md"));
        assert_eq!(files[0].path, "a\u{200b}/b\n.md");
        for (not_shown, said) in [
            (NotShown::default(), vec![]),
            (
                hides(1, 1, 0),
                vec!["a.md has a character you can't see. It's marked where it is."],
            ),
            (
                hides(3, 0, 0),
                vec!["a.md has 3 characters you can't see. They can't be marked here."],
            ),
            (
                hides(3, 2, 40_000),
                vec![
                    "a.md has 3 characters you can't see. Only 2 can be marked here.",
                    "a.md is too long to show. The last 40 KB isn't here, but agents get it too.",
                ],
            ),
        ] {
            assert_eq!(notices("a.md", &not_shown), said);
        }
    }
}
