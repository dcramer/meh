use crate::{
    gateway::shared::github::{Contents, EntryKind, TreeEntry},
    packs::{
        MOST_BYTES, Pack, Packed,
        frontmatter::{About, for_agents},
        is_a_name,
    },
};
use meh_link::pairing::Bytes;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path},
};

const SHEET: &str = "SKILL.md";
const LARGEST_SHEET: usize = 1024 * 1024;
const LONGEST_PATH: usize = 1024;
const MOST_SHEETS: usize = 10_000;
const MOST_SKILLS: usize = 1_000;
const MOST_FILES: usize = 10_000;
const NOT_FOR_USE: [&str; 6] = [
    "examples",
    "fixtures",
    "node_modules",
    "templates",
    "test",
    "tests",
];

#[derive(Debug, thiserror::Error)]
pub enum Unusable {
    #[error("it has no skills")]
    NoSkills,
    #[error("its skills are bigger than {} MB", MOST_BYTES / 1024 / 1024)]
    TooBig,
    #[error("it has more than {MOST_SKILLS} skills")]
    TooManySkills,
    #[error("its skills have more than {MOST_FILES} files")]
    TooManyFiles,
}

pub struct Opened {
    pub pack: Pack,
    pub abouts: BTreeMap<String, String>,
}

struct File {
    object: String,
    is_program: bool,
}

#[derive(Default)]
pub struct Listing {
    files: BTreeMap<String, File>,
    link_objects: BTreeMap<String, String>,
    links: BTreeMap<String, String>,
}

pub struct Chosen {
    listing: Listing,
    places: Places,
    abouts: BTreeMap<String, String>,
}

impl Listing {
    pub fn of(entries: Vec<TreeEntry>) -> Result<Self, Unusable> {
        let mut listing = Self::default();
        for TreeEntry { path, kind, object } in entries {
            let Some(path) = plain(Path::new(&path)).filter(|path| !path.is_empty()) else {
                continue;
            };
            if kind == EntryKind::Link {
                listing.link_objects.insert(path, object);
                continue;
            }
            let is_program = kind == EntryKind::Program;
            listing.files.insert(path, File { object, is_program });
        }
        if listing.sheets().nth(MOST_SHEETS).is_some() {
            return Err(Unusable::TooManySkills);
        }
        Ok(listing)
    }

    fn sheets(&self) -> impl Iterator<Item = (&str, &File)> {
        let files = self.files.iter();
        let sheets = files.filter(|(path, _)| name_of(path) == SHEET);
        sheets.map(|(path, file)| (folder_of(path), file))
    }

    pub fn needs_to_choose(&self) -> BTreeSet<String> {
        let sheets = self.sheets().map(|(_, file)| &file.object);
        sheets.chain(self.link_objects.values()).cloned().collect()
    }

    pub fn choose(mut self, contents: &Contents, repository: &str) -> Result<Chosen, Unusable> {
        for (path, object) in std::mem::take(&mut self.link_objects) {
            let to = contents.get(&object).and_then(|to| str::from_utf8(to).ok());
            let to = to.and_then(|to| plain(&Path::new(folder_of(&path)).join(to)));
            if let Some(to) = to {
                self.links.insert(path, to);
            }
        }
        let sheets = self.sheets().map(|(folder, file)| {
            let sheet = contents.get(&file.object).map_or(&[][..], Vec::as_slice);
            let sheet = &sheet[..sheet.len().min(LARGEST_SHEET)];
            (
                folder.to_owned(),
                for_agents(&String::from_utf8_lossy(sheet)),
            )
        });
        let sheets: BTreeMap<_, _> = sheets.collect();
        let chosen = choose(&sheets, repository);
        if chosen.is_empty() {
            return Err(Unusable::NoSkills);
        }
        if chosen.len() > MOST_SKILLS {
            return Err(Unusable::TooManySkills);
        }
        let places = wanted(&self, &chosen)?;
        let abouts = chosen
            .into_iter()
            .map(|(name, folder)| (name, sheets[&folder].description.clone()));
        Ok(Chosen {
            places,
            abouts: abouts.collect(),
            listing: self,
        })
    }
}

impl Chosen {
    pub fn needs(&self) -> BTreeSet<String> {
        let paths = self.places.keys();
        paths
            .map(|path| self.listing.files[path].object.clone())
            .collect()
    }

    pub fn opened(self, contents: &Contents) -> Result<Opened, Unusable> {
        let mut pack = Pack::default();
        let mut room = MOST_BYTES;
        for (path, places) in &self.places {
            let File { object, is_program } = &self.listing.files[path];
            let content = contents.get(object).cloned().unwrap_or_default();
            for (skill, inside) in places {
                room = room
                    .checked_sub(content.len() as u64)
                    .ok_or(Unusable::TooBig)?;
                let file = Packed {
                    is_program: *is_program,
                    content: Bytes(content.clone()),
                };
                let files = pack.skills.entry(skill.clone()).or_default();
                files.insert(inside.clone(), file);
            }
        }
        Ok(Opened {
            pack,
            abouts: self.abouts,
        })
    }
}

fn plain(path: &Path) -> Option<String> {
    let mut parts = vec![];
    for part in path.components() {
        match part {
            Component::Normal(part) => parts.push(part.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => drop(parts.pop()?),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/")).filter(|path| path.len() <= LONGEST_PATH)
}

fn name_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn inside<'a>(folder: &str, path: &'a str) -> Option<&'a str> {
    match folder {
        "" => Some(path),
        _ => path.strip_prefix(folder)?.strip_prefix('/'),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Published,
    ForAgentsHere,
    Elsewhere,
}

fn kind(folder: &str) -> Kind {
    let above: Vec<_> = folder_of(folder).split('/').collect();
    let has = |is: fn(&str) -> bool| above.iter().any(|part| is(part));
    if !has(|part| part == "skills") || has(|part| NOT_FOR_USE.contains(&part)) {
        return Kind::Elsewhere;
    }
    match has(|part| part.starts_with('.')) {
        true => Kind::ForAgentsHere,
        false => Kind::Published,
    }
}

fn choose(sheets: &BTreeMap<String, About>, repository: &str) -> BTreeMap<String, String> {
    let Some(best) = sheets.keys().map(|folder| kind(folder)).min() else {
        return BTreeMap::new();
    };
    let mut folders: Vec<_> = sheets
        .keys()
        .filter(|folder| kind(folder) == best)
        .map(String::as_str)
        .collect();
    folders.sort_by_key(|folder| (folder.split('/').count(), folder.len(), *folder));
    let mut chosen = BTreeMap::new();
    let mut taken: Vec<&str> = vec![];
    for folder in folders {
        if taken.iter().any(|outer| inside(outer, folder).is_some()) {
            continue;
        }
        taken.push(folder);
        let of_folder = match folder {
            "" => name_of(repository),
            _ => name_of(folder),
        };
        let names = [sheets[folder].name.as_str(), of_folder];
        if let Some(name) = names.into_iter().find(|name| is_a_name(name)) {
            chosen
                .entry(name.to_owned())
                .or_insert_with(|| folder.to_owned());
        }
    }
    chosen
}

type Places = BTreeMap<String, Vec<(String, String)>>;

#[derive(Default)]
struct Wants {
    places: Places,
    count: usize,
}

impl Wants {
    fn add(&mut self, from: &str, skill: &str, to: String) -> Result<(), Unusable> {
        self.count += 1;
        if self.count > MOST_FILES {
            return Err(Unusable::TooManyFiles);
        }
        let places = self.places.entry(from.to_owned()).or_default();
        places.push((skill.to_owned(), to));
        Ok(())
    }
}

fn start_of(folder: &str) -> String {
    match folder {
        "" => String::new(),
        _ => format!("{folder}/"),
    }
}

impl Listing {
    fn files_in(&self, folder: &str) -> impl Iterator<Item = (&str, &str)> {
        let start = start_of(folder);
        let files = self.files.range(start.clone()..);
        files.map_while(move |(path, _)| Some((&**path, path.strip_prefix(&start)?)))
    }

    fn links_in(&self, folder: &str) -> impl Iterator<Item = (&str, &str, &str)> {
        let start = start_of(folder);
        let links = self.links.range(start.clone()..);
        links.map_while(move |(link, to)| Some((&**link, link.strip_prefix(&start)?, &**to)))
    }
}

fn wanted(listing: &Listing, chosen: &BTreeMap<String, String>) -> Result<Places, Unusable> {
    let mut wants = Wants::default();
    for (skill, folder) in chosen {
        for (path, to) in listing.files_in(folder) {
            wants.add(path, skill, to.to_owned())?;
        }
        for (link, to, target) in listing.links_in(folder) {
            if listing.files.contains_key(target) {
                wants.add(target, skill, to.to_owned())?;
                continue;
            }
            if target.is_empty() || inside(target, link).is_some() {
                continue;
            }
            for (path, rest) in listing.files_in(target) {
                wants.add(path, skill, format!("{to}/{rest}"))?;
            }
        }
    }
    Ok(wants.places)
}

#[cfg(test)]
mod tests {
    use super::*;
    enum Item<'a> {
        File(&'a str, &'a str),
        Program(&'a str, &'a str),
        Link(&'a str, &'a str),
    }
    use Item::{File as Doc, Link, Program};

    fn opened(items: &[Item<'_>]) -> Result<Opened, Unusable> {
        let mut contents = Contents::new();
        let entries = items.iter().enumerate().map(|(at, item)| {
            let (kind, path, content) = match item {
                Doc(path, content) => (EntryKind::File, path, content),
                Program(path, content) => (EntryKind::Program, path, content),
                Link(path, to) => (EntryKind::Link, path, to),
            };
            let object = at.to_string();
            contents.insert(object.clone(), content.as_bytes().to_vec());
            let path = (*path).to_owned();
            TreeEntry { path, kind, object }
        });
        let listing = Listing::of(entries.collect())?;
        listing.choose(&contents, "acme/skills")?.opened(&contents)
    }

    fn files(opened: &Opened, skill: &str) -> Vec<String> {
        opened.pack.skills[skill].keys().cloned().collect()
    }

    fn names(items: &[Item<'_>]) -> Vec<String> {
        opened(items).unwrap().pack.skills.into_keys().collect()
    }

    const SHIP: &str = "---\nname: ship\ndescription: Ships it\n---\nShip.";

    #[test]
    fn a_skill_is_its_folder_with_its_programs() {
        let opened = opened(&[
            Doc("README.md", "hello"),
            Doc("skills/ship/SKILL.md", SHIP),
            Program("skills/ship/scripts/go.sh", "go"),
            Doc("skills/ship/more/SKILL.md", "a part of it"),
            Doc("skills/plain/SKILL.md", "no header"),
        ])
        .unwrap();
        let ship = ["SKILL.md", "more/SKILL.md", "scripts/go.sh"];
        assert_eq!(files(&opened, "ship"), ship);
        assert!(opened.pack.skills["ship"]["scripts/go.sh"].is_program);
        assert!(!opened.pack.skills["ship"]["SKILL.md"].is_program);
        assert_eq!(files(&opened, "plain"), ["SKILL.md"]);
        assert_eq!(opened.abouts["ship"], "Ships it");
        assert_eq!(opened.abouts.len(), 2);
    }

    #[test]
    fn those_meant_for_others_win_over_those_for_working_on_the_repository() {
        let published = Doc("plugins/a/skills/test/SKILL.md", "");
        let for_agents = Doc(".claude/skills/two/SKILL.md", "");
        let a_fixture = Doc("tests/skills/three/SKILL.md", "");
        let elsewhere = Doc("four/SKILL.md", "");
        let all = [published, for_agents, a_fixture, elsewhere];
        assert_eq!(names(&all), ["test"]);
        assert_eq!(names(&all[1..]), ["two"]);
        assert_eq!(names(&all[2..]), ["four", "three"]);
        assert_eq!(names(&[Doc("SKILL.md", "")]), ["skills"]);
        assert!(matches!(
            opened(&[Doc("README.md", "")]),
            Err(Unusable::NoSkills)
        ));
    }

    #[test]
    fn a_name_found_twice_is_the_one_nearest_the_top() {
        let near = Doc("skills/ship/SKILL.md", SHIP);
        let far = Doc("plugins/a/skills/other/SKILL.md", SHIP);
        let opened = opened(&[far, near, Doc("skills/ship/near", "")]).unwrap();
        assert_eq!(files(&opened, "ship"), ["SKILL.md", "near"]);
        assert_eq!(opened.pack.skills.len(), 1);
    }

    #[test]
    fn a_link_brings_what_it_points_at_and_only_from_the_repository() {
        let opened = opened(&[
            Doc("LICENSE", "free"),
            Doc("shared/a.md", "a"),
            Doc("shared/deep/b.md", "b"),
            Doc("skills/ship/SKILL.md", SHIP),
            Link("skills/ship/LICENSE", "../../LICENSE"),
            Link("skills/ship/shared", "../../shared"),
            Link("skills/ship/passwd", "/etc/passwd"),
            Link("skills/ship/up", "../../../../up"),
            Link("skills/ship/all", "../.."),
            Link("skills/ship/self", "."),
        ])
        .unwrap();
        let ship = ["LICENSE", "SKILL.md", "shared/a.md", "shared/deep/b.md"];
        assert_eq!(files(&opened, "ship"), ship);
        assert_eq!(opened.pack.skills["ship"]["LICENSE"].content.0, b"free");
    }

    #[test]
    fn a_name_that_isnt_one_gives_way_to_its_folders() {
        let odd = "---\nname: ../../out\n---\n";
        assert_eq!(names(&[Doc("skills/ship/SKILL.md", odd)]), ["ship"]);
        assert_eq!(
            names(&[
                Doc("skills/a b/SKILL.md", odd),
                Doc("skills/c/SKILL.md", "")
            ]),
            ["c"]
        );
    }

    #[test]
    fn too_much_is_refused() {
        let large = "x".repeat(MOST_BYTES as usize / 2 + 1);
        let sheet = Doc("skills/ship/SKILL.md", SHIP);
        let one = Doc("skills/ship/one", &large);
        let two = Link("skills/ship/two", "one");
        assert_eq!(names(&[sheet, one]), ["ship"]);
        let sheet = Doc("skills/ship/SKILL.md", SHIP);
        let one = Doc("skills/ship/one", &large);
        assert!(matches!(opened(&[sheet, one, two]), Err(Unusable::TooBig)));
    }

    #[test]
    fn links_cant_multiply_files_without_end() {
        let many = 1_000;
        let files: Vec<_> = (0..many).map(|at| format!("shared/{at}")).collect();
        let links: Vec<_> = (0..many).map(|at| format!("skills/ship/{at}")).collect();
        let files = files.iter().map(|path| Doc(path, ""));
        let links = links.iter().map(|path| Link(path, "../../shared"));
        let sheet = Doc("skills/ship/SKILL.md", SHIP);
        let all: Vec<_> = [sheet].into_iter().chain(files).chain(links).collect();
        assert!(matches!(opened(&all), Err(Unusable::TooManyFiles)));
    }

    #[test]
    fn too_many_skills_are_refused() {
        let sheets: Vec<_> = (0..=MOST_SKILLS)
            .map(|at| format!("skills/{at}/SKILL.md"))
            .collect();
        let sheets: Vec<_> = sheets.iter().map(|path| Doc(path, "")).collect();
        assert!(matches!(opened(&sheets), Err(Unusable::TooManySkills)));
        assert_eq!(names(&sheets[1..]).len(), MOST_SKILLS);
    }
}
