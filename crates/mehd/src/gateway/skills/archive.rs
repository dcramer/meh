use crate::packs::{
    MOST_BYTES, Pack, Packed,
    about::{About, about},
    is_a_name,
};
use flate2::read::GzDecoder;
use meh_link::pairing::Bytes;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read},
    path::{Component, Path},
};
use tar::{Archive, EntryType};

const SHEET: &str = "SKILL.md";
const LARGEST_SHEET: u64 = 1024 * 1024;
const LARGEST_OPENED: u64 = 2 * 1024 * 1024 * 1024;
const LONGEST_PATH: usize = 1024;
const MOST_LISTED: usize = 500_000;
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
    #[error("it has too many files")]
    TooManyListed,
    #[error("couldn't read what GitHub sent: {0}")]
    Unreadable(#[from] io::Error),
}

pub struct Opened {
    pub pack: Pack,
    pub abouts: BTreeMap<String, String>,
}

#[derive(Default)]
struct Listing {
    files: BTreeSet<String>,
    links: BTreeMap<String, String>,
    sheets: BTreeMap<String, About>,
}

pub fn open(archive: &Path, repository: &str) -> Result<Opened, Unusable> {
    let listing = list(archive)?;
    let chosen = choose(&listing.sheets, repository);
    if chosen.is_empty() {
        return Err(Unusable::NoSkills);
    }
    if chosen.len() > MOST_SKILLS {
        return Err(Unusable::TooManySkills);
    }
    let wanted = wanted(&listing, &chosen)?;
    let mut pack = Pack::default();
    let mut room = MOST_BYTES;
    each(archive, |path, mut entry| {
        let Some(places) = wanted.get(&path) else {
            return Ok(());
        };
        let is_program = entry.header().mode()? & 0o111 != 0;
        let mut content = vec![];
        entry.by_ref().take(room + 1).read_to_end(&mut content)?;
        for (skill, inside) in places {
            room = room
                .checked_sub(content.len() as u64)
                .ok_or(Unusable::TooBig)?;
            let content = Bytes(content.clone());
            let file = Packed {
                is_program,
                content,
            };
            let files = pack.skills.entry(skill.clone()).or_default();
            files.insert(inside.clone(), file);
        }
        Ok(())
    })?;
    let abouts = chosen
        .into_iter()
        .map(|(name, folder)| (name, listing.sheets[&folder].description.clone()));
    let abouts = abouts.collect();
    Ok(Opened { pack, abouts })
}

fn each(
    archive: &Path,
    mut take: impl FnMut(String, tar::Entry<'_, io::Take<GzDecoder<File>>>) -> Result<(), Unusable>,
) -> Result<(), Unusable> {
    let opened = GzDecoder::new(File::open(archive)?).take(LARGEST_OPENED);
    let mut archive = Archive::new(opened);
    for entry in archive.entries()? {
        let entry = entry?;
        let path = entry.path()?.into_owned();
        let mut parts = path.components();
        parts.next();
        if let Some(path) = plain(parts.as_path()).filter(|path| !path.is_empty()) {
            take(path, entry)?;
        }
    }
    Ok(())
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

fn list(archive: &Path) -> Result<Listing, Unusable> {
    let mut listing = Listing::default();
    each(archive, |path, mut entry| {
        match entry.header().entry_type() {
            EntryType::Regular | EntryType::Continuous => {
                if name_of(&path) == SHEET {
                    let mut sheet = vec![];
                    entry.by_ref().take(LARGEST_SHEET).read_to_end(&mut sheet)?;
                    let folder = folder_of(&path).to_owned();
                    let about = about(&String::from_utf8_lossy(&sheet));
                    listing.sheets.insert(folder, about);
                    if listing.sheets.len() > MOST_SHEETS {
                        return Err(Unusable::TooManySkills);
                    }
                }
                listing.files.insert(path);
            }
            EntryType::Symlink => {
                let to = entry.link_name()?;
                let to = to.and_then(|to| plain(&Path::new(folder_of(&path)).join(to)));
                if let Some(to) = to {
                    listing.links.insert(path, to);
                }
            }
            _ => {}
        }
        match listing.files.len() + listing.links.len() > MOST_LISTED {
            true => Err(Unusable::TooManyListed),
            false => Ok(()),
        }
    })?;
    Ok(listing)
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
        let files = self.files.range(start.clone()..).map(String::as_str);
        files.map_while(move |path| Some((path, path.strip_prefix(&start)?)))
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
            if listing.files.contains(target) {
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
pub mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::path::PathBuf;

    pub enum Item<'a> {
        File(&'a str, &'a str),
        Program(&'a str, &'a str),
        Link(&'a str, &'a str),
    }
    use Item::{File as Doc, Link, Program};

    pub fn archive(items: &[Item<'_>]) -> Vec<u8> {
        let mut builder = tar::Builder::new(GzEncoder::new(vec![], Compression::fast()));
        for item in items {
            let mut header = tar::Header::new_gnu();
            let (path, content) = match item {
                Doc(path, content) | Program(path, content) => (path, *content),
                Link(path, _) => (path, ""),
            };
            let path = format!("acme-skills-0f/{path}");
            header.set_mode(match item {
                Program(..) => 0o755,
                _ => 0o644,
            });
            header.set_size(content.len() as u64);
            if let Link(_, to) = item {
                header.set_entry_type(EntryType::Symlink);
                builder.append_link(&mut header, path, to).unwrap();
            } else {
                let content = content.as_bytes();
                builder.append_data(&mut header, path, content).unwrap();
            }
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    struct Saved(PathBuf);

    impl Drop for Saved {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn opened(items: &[Item<'_>]) -> Result<Opened, Unusable> {
        let name = format!("meh-archive-{:x}", rand::random::<u64>());
        let saved = Saved(std::env::temp_dir().join(name));
        std::fs::write(&saved.0, archive(items)).unwrap();
        open(&saved.0, "acme/skills")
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
