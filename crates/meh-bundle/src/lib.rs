use meh_proto::extension::{CODE, Package};

struct Folder {
    name: &'static str,
    manifest: &'static str,
    files: &'static [(&'static str, &'static str)],
}

macro_rules! folders {
    ($($name:literal [$($file:literal),*]),+ $(,)?) => {
        &[$(Folder {
            name: $name,
            manifest: from!($name, "plugin.json"),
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
    "android-emulator" ["mcp.json", "server.mjs"],
    "antigravity" [],
    "blender" ["mcp.json", "server.mjs", "view.py"],
    "browser" ["mcp.json", "server.mjs"],
    "changes" ["tools.meh/main.ts"],
    "claude" [],
    "codex" [],
    "files" ["tools.meh/main.ts"],
    "github" [],
    "graph" ["tools.meh/main.ts"],
    "ios-simulator" ["mcp.json", "server.mjs"],
    "openrouter" [],
    "pi" ["adapter.mjs", "asked.mjs", "inside.mjs", "lines.mjs", "probe.mjs", "session.mjs", "settings.mjs", "steps.mjs"],
    "sentry" ["mcp.json", "tools.meh/main.ts"],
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
    package
}

fn folder(name: &str) -> &'static Folder {
    let found = ALL.iter().find(|folder| folder.name == name);
    found.unwrap_or_else(|| panic!("meh brings no extension called {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::MANIFEST;
    use std::{collections::BTreeMap, fs, path::Path};

    const NOT_PACKED: &str = "test";

    fn files_in(folder: &Path, within: &str) -> Vec<String> {
        let all = fs::read_dir(folder.join(within)).unwrap();
        let all = all.flat_map(|file| {
            let file = file.unwrap();
            let name = file.file_name().into_string().unwrap();
            let path = format!("{within}{name}");
            match file.file_type().unwrap().is_dir() {
                true if path == NOT_PACKED => vec![],
                true => files_in(folder, &format!("{path}/")),
                false => vec![path],
            }
        });
        all.collect()
    }

    #[test]
    fn every_folder_is_packed_with_all_of_its_files_but_the_tests() {
        let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions");
        let folders = fs::read_dir(&all).unwrap().map(|its| its.unwrap());
        let folders = folders.map(|its| {
            let mut files = files_in(&its.path(), "");
            files.sort();
            (its.file_name().into_string().unwrap(), files)
        });
        let packed = ALL.iter().map(|its| {
            let files = its.files.iter().map(|(at, _)| (*at).to_owned());
            let mut files: Vec<_> = files.chain([MANIFEST.to_owned()]).collect();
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
    fn each_is_called_like_its_folder() {
        for name in names() {
            assert_eq!(package(name).name().as_deref(), Ok(name));
        }
    }
}
