use super::{super::validate_package_migrations, Entry};
use crate::shared::{
    error::Error,
    github::{CloneError, Contents, EntryKind, RepositoryClone, TreeEntry},
};
use meh_extensions::Extension;
use meh_proto::extension::{
    Brought, InstalledExtension, MANIFEST, MOST_FILES, Package, READ_FIRST, SERVERS,
    SINCE_DATABASE, as_written, is_migration_path, is_name, package_of, too_big, too_many_files,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub const MOST_EXTENSIONS: usize = 100;
const LARGEST_REPOSITORY: u64 = 32 * 1024 * 1024;
const FOLDER: &str = "extensions/";
const SKILL: &str = "SKILL.md";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunsSql {
    InMemory,
    Never,
}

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

    fn has_database_api(&self, contents: &Contents) -> bool {
        self.text(MANIFEST, contents)
            .and_then(|manifest| as_written(&manifest)["api"].as_u64())
            .is_some_and(|api| api >= SINCE_DATABASE as u64)
    }

    fn brought(&self, contents: &Contents) -> Vec<&String> {
        let has_migrations = self.has_database_api(contents);
        let both = self
            .text(MANIFEST, contents)
            .zip(self.text(SERVERS, contents));
        let brought = both.map(|(manifest, servers)| Brought::by(&manifest, &servers));
        let brought = brought.unwrap_or_default();
        let its = self
            .objects
            .iter()
            .filter(|(path, _)| brought.has(path) || (has_migrations && is_migration_path(path)));
        its.map(|(_, object)| object).collect()
    }

    fn read(
        &self,
        repository: &str,
        contents: &Contents,
        runs_sql: RunsSql,
    ) -> (Entry, Option<Package>) {
        let has_migrations = self.has_database_api(contents);
        let invalid_migration = has_migrations.then(|| {
            self.objects.iter().find_map(|(path, object)| {
                if !is_migration_path(path) {
                    return None;
                }
                let bytes = contents.get(object)?;
                str::from_utf8(bytes)
                    .is_err()
                    .then(|| format!("{path} isn't UTF-8 text"))
            })
        });
        let paths = self.objects.keys();
        let texts = paths.filter_map(|path| {
            if !has_migrations && is_migration_path(path) {
                return None;
            }
            Some((path.clone(), self.text(path, contents)?))
        });
        let read = if let Some(Some(why)) = invalid_migration {
            Err(why)
        } else if self.brought(contents).len() > MOST_FILES {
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
            if runs_sql == RunsSql::InMemory {
                validate_package_migrations(&package)?;
            }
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

fn read_all(
    repository: &str,
    folders: &[Folder],
    contents: &Contents,
    runs_sql: RunsSql,
) -> Reading {
    let mut reading = Reading::default();
    let mut names = BTreeMap::<String, usize>::new();
    let read = folders
        .iter()
        .map(|its| its.read(repository, contents, runs_sql));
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
    runs_sql: RunsSql,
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
    let reads = move || read_all(&name, &folders, &contents, runs_sql);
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
    use serde_json::json;

    #[test]
    fn invalid_utf8_migration_fails_for_api_19_and_is_ignored_for_api_18() {
        let manifest_19 = json!({
            "name": "toy",
            "description": "Toy",
            "extensions": {"tools.meh": {
                "api": 19,
                "name": "Toy",
                "panel": {"name": "Toy", "icon": "box"},
                "page": {"of": "account"},
                "account": {
                    "authorize": "https://acme.dev/a",
                    "token": "https://acme.dev/t",
                    "client": "1",
                    "hosts": {"acme.dev": "Bearer"},
                },
                "scopes": {"database": true},
            }}
        })
        .to_string();
        let code = "import { extension, ui } from \"meh\"; export default extension({ panel: { render: () => ui.nothing(\"ok\") } });";
        let folder = Folder {
            path: "extensions/toy/".to_owned(),
            objects: [
                ("plugin.json".to_owned(), "m".to_owned()),
                ("tools.meh/main.ts".to_owned(), "c".to_owned()),
                (
                    "tools.meh/migrations/001_init.sql".to_owned(),
                    "s".to_owned(),
                ),
            ]
            .into(),
        };
        let contents: Contents = [
            ("m".to_owned(), manifest_19.into_bytes()),
            ("c".to_owned(), code.as_bytes().to_vec()),
            ("s".to_owned(), vec![0xff, 0xfe]),
        ]
        .into();
        let (entry, package) = folder.read("acme/tools", &contents, RunsSql::InMemory);
        assert!(package.is_none());
        assert!(
            entry
                .unusable
                .as_deref()
                .is_some_and(|why| why.contains("UTF-8")),
            "{entry:?}"
        );

        let manifest_18 = json!({
            "name": "toy",
            "description": "Toy",
            "extensions": {"tools.meh": {
                "api": 18,
                "name": "Toy",
                "panel": {"name": "Toy", "icon": "box"},
            }}
        })
        .to_string();
        let contents_18: Contents = [
            ("m".to_owned(), manifest_18.into_bytes()),
            ("c".to_owned(), code.as_bytes().to_vec()),
            ("s".to_owned(), vec![0xff, 0xfe]),
        ]
        .into();
        assert!(!folder.brought(&contents_18).contains(&&"s".to_owned()));
        let (entry_18, package_18) = folder.read("acme/tools", &contents_18, RunsSql::InMemory);
        assert!(package_18.is_some(), "{entry_18:?}");
    }

    #[test]
    fn api_18_sibling_ignores_migration_blob_shared_with_api_19_sibling() {
        let manifest_19 = json!({
            "name": "v19",
            "description": "V19",
            "extensions": {"tools.meh": {
                "api": 19,
                "name": "V19",
                "panel": {"name": "V19", "icon": "box"},
                "page": {"of": "account"},
                "account": {
                    "authorize": "https://acme.dev/a",
                    "token": "https://acme.dev/t",
                    "client": "1",
                    "hosts": {"acme.dev": "Bearer"},
                },
                "scopes": {"database": true},
            }}
        })
        .to_string();
        let manifest_18 = json!({
            "name": "v18",
            "description": "V18",
            "extensions": {"tools.meh": {
                "api": 18,
                "name": "V18",
                "panel": {"name": "V18", "icon": "box"},
            }}
        })
        .to_string();
        let code = "import { extension, ui } from \"meh\"; export default extension({ panel: { render: () => ui.nothing(\"ok\") } });";
        let sql = "CREATE TABLE items (id INTEGER PRIMARY KEY);";
        let folders = vec![
            Folder {
                path: "extensions/v19/".to_owned(),
                objects: [
                    ("plugin.json".to_owned(), "m19".to_owned()),
                    ("tools.meh/main.ts".to_owned(), "c".to_owned()),
                    (
                        "tools.meh/migrations/001_init.sql".to_owned(),
                        "shared_sql".to_owned(),
                    ),
                ]
                .into(),
            },
            Folder {
                path: "extensions/v18/".to_owned(),
                objects: [
                    ("plugin.json".to_owned(), "m18".to_owned()),
                    ("tools.meh/main.ts".to_owned(), "c".to_owned()),
                    (
                        "tools.meh/migrations/001_init.sql".to_owned(),
                        "shared_sql".to_owned(),
                    ),
                ]
                .into(),
            },
        ];
        let contents: Contents = [
            ("m19".to_owned(), manifest_19.into_bytes()),
            ("m18".to_owned(), manifest_18.into_bytes()),
            ("c".to_owned(), code.as_bytes().to_vec()),
            ("shared_sql".to_owned(), sql.as_bytes().to_vec()),
        ]
        .into();

        let reading = read_all("acme/tools", &folders, &contents, RunsSql::InMemory);
        assert_eq!(reading.entries.len(), 2);
        let entry_19 = reading.entries.iter().find(|e| e.name == "v19").unwrap();
        let entry_18 = reading.entries.iter().find(|e| e.name == "v18").unwrap();
        assert_eq!(entry_19.unusable, None);
        assert_eq!(entry_18.unusable, None);
        assert_eq!(reading.packages[&entry_19.mark].migrations.len(), 1);
        assert!(reading.packages[&entry_18.mark].migrations.is_empty());
    }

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
