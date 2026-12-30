use super::Entry;
use crate::shared::{
    error::Error,
    github::{CloneError, Contents, EntryKind, RepositoryClone, TreeEntry},
};
use meh_extensions::Extension;
use meh_proto::extension::{
    Brought, InstalledExtension, MANIFEST, MOST_FILES, Package, READ_FIRST, SERVERS, as_written,
    is_name, package_of, too_big, too_many_files,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub const MOST_EXTENSIONS: usize = 100;
const LARGEST_REPOSITORY: u64 = 32 * 1024 * 1024;
const FOLDER: &str = "extensions/";
const SKILL: &str = "SKILL.md";

pub enum Unreadable {
    ForNow(Error),
    AsLongAsItsThis { why: String, has_skills: bool },
}

impl From<CloneError> for Unreadable {
    fn from(error: CloneError) -> Self {
        match error {
            CloneError::TooBig | CloneError::TooManyFiles => Self::AsLongAsItsThis {
                why: error.to_string(),
                has_skills: false,
            },
            CloneError::NoSuchCommit => Self::ForNow(Error::NotFound(error.to_string())),
            CloneError::ForNow(error) => Self::ForNow(error),
        }
    }
}

impl From<Unreadable> for Error {
    fn from(why: Unreadable) -> Self {
        match why {
            Unreadable::ForNow(error) => error,
            Unreadable::AsLongAsItsThis { why, .. } => Self::Refused(why),
        }
    }
}

#[derive(Default)]
pub struct Reading {
    pub has_skills: bool,
    pub entries: Vec<Entry>,
    pub packages: BTreeMap<String, Package>,
}

struct Folder {
    path: String,
    objects: BTreeMap<String, String>,
}

fn is_manifest_of_one(path: &str) -> Option<&str> {
    let folder = path.strip_prefix(FOLDER)?.strip_suffix(MANIFEST)?;
    let folder = folder.strip_suffix('/')?;
    (!folder.is_empty() && !folder.contains('/')).then_some(folder)
}

fn folders(tree: &[TreeEntry]) -> Vec<Folder> {
    let files = || tree.iter().filter(|its| its.kind != EntryKind::Link);
    let paths: Vec<_> = match files().any(|its| its.path == MANIFEST) {
        true => vec![String::new()],
        false => files()
            .filter_map(|its| is_manifest_of_one(&its.path))
            .map(|folder| format!("{FOLDER}{folder}/"))
            .collect(),
    };
    let mut folders: Vec<_> = paths
        .into_iter()
        .map(|path| Folder {
            path,
            objects: BTreeMap::new(),
        })
        .collect();
    folders.sort_by(|a, b| a.path.cmp(&b.path));
    for file in files() {
        let at = folders.partition_point(|folder| folder.path <= file.path);
        let folder = at.checked_sub(1).map(|at| &mut folders[at]);
        if let Some(folder) = folder
            && let Some(path) = file.path.strip_prefix(&folder.path)
        {
            let object = file.object.clone();
            folder.objects.insert(path.to_owned(), object);
        }
    }
    folders
}

fn has_skills(tree: &[TreeEntry]) -> bool {
    tree.iter().any(|its| {
        let name = its.path.rsplit('/').next();
        its.kind != EntryKind::Link && name == Some(SKILL) && !its.path.starts_with(FOLDER)
    })
}

impl Folder {
    fn name(&self) -> &str {
        let path = self.path.trim_end_matches('/');
        path.strip_prefix(FOLDER).unwrap_or(path)
    }

    fn text(&self, file: &str, contents: &Contents) -> Option<Arc<str>> {
        let content = contents.get(self.objects.get(file)?)?;
        str::from_utf8(content).ok().map(Arc::from)
    }

    fn is_for_meh(&self, contents: &Contents) -> bool {
        let manifest = self.text(MANIFEST, contents);
        manifest.is_none_or(|manifest| {
            let is_readable = serde_json::from_str::<serde_json::Value>(&manifest).is_ok();
            !is_readable || !as_written(&manifest).is_null()
        })
    }

    fn brought(&self, contents: &Contents) -> Vec<&String> {
        let both = self
            .text(MANIFEST, contents)
            .zip(self.text(SERVERS, contents));
        let brought = both.map(|(manifest, servers)| Brought::by(&manifest, &servers));
        let brought = brought.unwrap_or_default();
        let its = self.objects.iter().filter(|(path, _)| brought.has(path));
        its.map(|(_, object)| object).collect()
    }

    fn read(&self, repository: &str, contents: &Contents) -> (Entry, Option<Package>) {
        let paths = self.objects.keys();
        let texts = paths.filter_map(|path| Some((path.clone(), self.text(path, contents)?)));
        let read = if self.brought(contents).len() > MOST_FILES {
            Err(too_many_files())
        } else {
            package_of(texts.collect())
        };
        let mut entry = Entry {
            folder: self.path.trim_end_matches('/').to_owned(),
            title: match self.name() {
                "" => repository.to_owned(),
                name => name.to_owned(),
            },
            ..Entry::default()
        };
        let usable = read.and_then(|package| {
            entry.name = package.name()?;
            let kept = InstalledExtension::without_files(&package);
            entry.icon = kept.icon().filter(|icon| is_name(icon));
            entry.needs_a_newer_meh = kept.needs_a_newer_meh();
            if let Some(title) = kept.name() {
                entry.title = title;
            }
            if !package.fits() {
                return Err(too_big());
            }
            Extension::tried(&package)?;
            Ok(package)
        });
        match usable {
            Ok(package) => {
                entry.mark = package.mark();
                (entry, Some(package))
            }
            Err(why) => {
                entry.unusable = Some(why);
                (entry, None)
            }
        }
    }
}

fn read_all(repository: &str, folders: &[Folder], contents: &Contents) -> Reading {
    let mut reading = Reading::default();
    let mut names = BTreeMap::<String, usize>::new();
    let read = folders.iter().map(|its| its.read(repository, contents));
    let read: Vec<_> = read.collect();
    for (entry, _) in read.iter().filter(|(entry, _)| !entry.name.is_empty()) {
        *names.entry(entry.name.clone()).or_default() += 1;
    }
    for (mut entry, package) in read {
        if names.get(&entry.name).is_some_and(|count| *count > 1) {
            entry.needs_a_newer_meh = false;
            entry.unusable = Some(format!("there are several called {}", entry.name));
            entry.mark = String::new();
        } else if let Some(package) = package {
            reading.packages.insert(entry.mark.clone(), package);
        }
        reading.entries.push(entry);
    }
    reading
}

pub async fn read(
    clone: &RepositoryClone,
    (name, commit): (&str, &str),
) -> Result<Reading, Unreadable> {
    let tree = clone.tree(commit).await?;
    let has_skills = has_skills(&tree);
    let mut folders = folders(&tree);
    if folders.len() > MOST_EXTENSIONS {
        let why = format!("it has over {MOST_EXTENSIONS} extensions");
        return Err(Unreadable::AsLongAsItsThis { why, has_skills });
    }
    let together = |error| match error {
        CloneError::TooBig => {
            let most = LARGEST_REPOSITORY / 1024 / 1024;
            let why = format!("its extensions are over {most} MB together");
            Unreadable::AsLongAsItsThis { why, has_skills }
        }
        error => error.into(),
    };
    let first = folders.iter().flat_map(|folder| {
        let objects = READ_FIRST.iter().filter_map(|its| folder.objects.get(*its));
        objects.cloned()
    });
    let first: BTreeSet<_> = first.collect();
    let mut contents = clone
        .contents(first, LARGEST_REPOSITORY)
        .await
        .map_err(together)?;
    folders.retain(|folder| folder.is_for_meh(&contents));
    let rest = folders.iter().flat_map(|its| {
        let brought = its.brought(&contents);
        let fits = brought.len() <= MOST_FILES;
        brought.into_iter().filter(move |_| fits).cloned()
    });
    let rest: BTreeSet<_> = rest.collect();
    contents.extend(
        clone
            .contents(rest, LARGEST_REPOSITORY)
            .await
            .map_err(together)?,
    );
    let name = name.to_owned();
    let reads = move || read_all(&name, &folders, &contents);
    let read = meh_telemetry::blocking(reads).await;
    let read = read.map_err(|error| {
        let why = format!("the gateway couldn't read its extensions: {error}");
        Unreadable::ForNow(Error::Refused(why))
    })?;
    Ok(Reading { has_skills, ..read })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_skills_skips_links_and_extensions_folder() {
        let entry = |path: &str, kind: EntryKind| TreeEntry {
            path: path.to_owned(),
            object: "obj".to_owned(),
            kind,
        };
        assert!(!has_skills(&[entry("skills/a/SKILL.md", EntryKind::Link)]));
        assert!(!has_skills(&[entry(
            "extensions/toy/SKILL.md",
            EntryKind::File
        )]));
        assert!(has_skills(&[entry("skills/a/SKILL.md", EntryKind::File)]));
    }
}
