use meh_proto::extension::{
    CODE, InstalledExtension, Package, PageSource, VIEW, VIEW_CODE, collect_migrations,
    is_migration_path,
};
use std::collections::BTreeMap;

const ITS_ICON: &str = "icon.svg";

struct Folder {
    name: &'static str,
    manifest: &'static str,
    drawings: &'static [(&'static str, &'static str)],
    files: &'static [(&'static str, &'static str)],
}

macro_rules! folders {
    ($($name:literal $(with $($drawing:literal)+)? [$($file:literal),*]),+ $(,)?) => {
        &[$(Folder {
            name: $name,
            manifest: from!($name, "plugin.json"),
            drawings: &[$($(($drawing, from!($name, $drawing))),+)?],
            files: &[$(($file, from!($name, $file))),*],
        }),+]
    };
}

macro_rules! from {
    ($name:literal, $file:literal) => {
        include_str!(concat!("../../../extensions/", $name, "/", $file))
    };
}

const ALL: &[Folder] = folders![
    "android-emulator" ["mcp.json", "server.mjs", "video_stream.mjs"],
    "antigravity" with "icon.svg" [],
    "blender" ["mcp.json", "server.mjs", "view.py"],
    "browser" ["mcp.json", "server.mjs", "video_stream.mjs"],
    "changes" ["tools.meh/main.ts"],
    "claude" with "icon.svg" [],
    "codex" with "icon.svg" [],
    "dibs" with "icon.svg" ["mcp.json", "tools.meh/main.ts"],
    "files" ["tools.meh/main.ts"],
    "github" with "icon.svg" [],
    "graph" ["tools.meh/main.ts", "tools.meh/view.html", "tools.meh/view.ts"],
    "ios-simulator" ["idb.mjs", "mcp.json", "server.mjs", "video_stream.mjs"],
    "opencode-go" with "icon.svg" [],
    "openrouter" with "icon.svg" [],
    "pi" with "icon.svg" "radius.svg" ["adapter.mjs", "ndjson.mjs", "pi_plugin.mjs", "probe.mjs", "rpc.mjs", "session.mjs", "settings.mjs", "steps.mjs", "thinking_summary.mjs"],
    "sentry" with "icon.svg" ["mcp.json", "tools.meh/main.ts", "tools.meh/migrations/001_init.sql"],
    "vercel" with "icon.svg" [],
];

pub fn names() -> impl Iterator<Item = &'static str> {
    ALL.iter().map(|folder| folder.name)
}

pub fn manifest(name: &str) -> &'static str {
    folder(name).manifest
}

pub fn package(name: &str) -> Package {
    let folder = folder(name);
    let mut package = Package::new(folder.manifest, "");
    let files = folder.files.iter();
    package.files = files
        .map(|(at, text)| ((*at).into(), (*text).into()))
        .collect();
    package.code = package.files.remove(CODE).unwrap_or_default();
    let view = [VIEW, VIEW_CODE].map(|file| package.files.remove(file));
    let [html, code] = view;
    package.view = PageSource::of(html, code).unwrap_or_else(|why| panic!("{name}: {why}"));
    let migration_paths: Vec<String> = package
        .files
        .keys()
        .filter(|path| is_migration_path(path))
        .cloned()
        .collect();
    let migration_entries: Vec<_> = migration_paths
        .into_iter()
        .filter_map(|path| Some((path.clone(), package.files.remove(&path)?)))
        .collect();
    package.migrations =
        collect_migrations(migration_entries).unwrap_or_else(|why| panic!("{name}: {why}"));
    package
}

pub fn drawings() -> BTreeMap<String, &'static str> {
    let drawn = ALL.iter().flat_map(|folder| {
        let icon = InstalledExtension::without_files(&Package::new(folder.manifest, "")).icon();
        let all = folder.drawings.iter();
        all.filter_map(move |(file, svg)| match *file {
            ITS_ICON => Some((icon.clone()?, *svg)),
            other => Some((other.strip_suffix(".svg")?.to_owned(), *svg)),
        })
    });
    drawn.collect()
}

fn folder(name: &str) -> &'static Folder {
    let found = ALL.iter().find(|folder| folder.name == name);
    found.unwrap_or_else(|| panic!("meh brings no extension called {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::MANIFEST;
    use std::{fs, path::Path};

    const NOT_PACKED: [&str; 2] = ["native", "test"];

    fn files_in(folder: &Path, within: &str) -> Vec<String> {
        let all = fs::read_dir(folder.join(within)).unwrap();
        let all = all.flat_map(|file| {
            let file = file.unwrap();
            let name = file.file_name().into_string().unwrap();
            let path = format!("{within}{name}");
            match file.file_type().unwrap().is_dir() {
                true if NOT_PACKED.contains(&&*path) => vec![],
                true => files_in(folder, &format!("{path}/")),
                false => vec![path],
            }
        });
        all.collect()
    }

    #[test]
    fn a_device_gets_every_file_of_a_program() {
        for name in names() {
            let its = package(name);
            let all: Vec<_> = its.files.keys().map(String::as_str).collect();
            assert_eq!(its.unpacked().unwrap(), all, "name each in {name}/mcp.json");
        }
    }

    #[test]
    fn every_folder_is_packed_with_all_of_its_files_but_the_tests() {
        let all =
            Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../extensions");
        let folders = fs::read_dir(&all).unwrap().map(|its| its.unwrap());
        let folders = folders.map(|its| {
            let mut files = files_in(&its.path(), "");
            files.sort();
            (its.file_name().into_string().unwrap(), files)
        });
        let packed = ALL.iter().map(|its| {
            let files = its.files.iter().map(|(at, _)| (*at).to_owned());
            let drawings = its.drawings.iter().map(|(file, _)| (*file).to_owned());
            let files = files.chain(drawings).chain([MANIFEST.to_owned()]);
            let mut files: Vec<_> = files.collect();
            files.sort();
            (its.name.to_owned(), files)
        });
        assert_eq!(
            packed.collect::<BTreeMap<_, _>>(),
            folders.collect::<BTreeMap<_, _>>(),
            "list each file in crates/meh-bundle/src/lib.rs"
        );
    }

    #[test]
    fn a_drawing_goes_by_the_name_of_its_icon_and_isnt_a_file_of_the_package() {
        let drawings = drawings();
        let drawn: usize = ALL.iter().map(|its| its.drawings.len()).sum();
        assert_eq!(drawings.len(), drawn, "each has its own icon");
        for name in names() {
            let package = package(name);
            let is_drawing = |file: &String| file.ends_with(".svg");
            assert!(!package.files.keys().any(is_drawing), "{name}");
            let kept = InstalledExtension::without_files(&package);
            if let Some(icon) = kept.provider().and_then(|_| kept.provider_icon()) {
                assert!(drawings.contains_key(&icon), "{name}");
            }
        }
    }

    #[test]
    fn each_is_called_like_its_folder() {
        for name in names() {
            assert_eq!(package(name).name().as_deref(), Ok(name));
        }
    }
}
