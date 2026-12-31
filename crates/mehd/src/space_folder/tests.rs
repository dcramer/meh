use super::*;
use meh_daemon_common::space_instructions::render_agents_md;
use meh_link::api::spaces::SpaceInputs;
use meh_proto::id::ProjectId;
use std::{
    fs,
    os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink},
};

struct Bench {
    dir: meh_testing::TestDir,
    folder: SpaceFolder,
}

impl Bench {
    fn new() -> Self {
        let dir = meh_testing::TestDir::new();
        let folder = SpaceFolder::new(&dir.join("spaces"), SpaceId::made_at(1));
        folder.create().unwrap();
        fs::write(dir.join("secret"), "a secret").unwrap();
        Self { dir, folder }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    fn links(&self, path: &str) {
        let path = self.at(path);
        if fs::symlink_metadata(&path).is_ok_and(|its| its.is_dir()) {
            fs::remove_dir_all(&path).unwrap();
        } else {
            fs::remove_file(&path).ok();
        }
        symlink(self.dir.join("secret"), path).unwrap();
    }

    fn secret_is_untouched(&self) {
        let secret = fs::read_to_string(self.dir.join("secret"));
        assert_eq!(secret.unwrap(), "a secret");
    }
}

fn is_unsafe<T: std::fmt::Debug>(result: Result<T>) -> bool {
    matches!(result, Err(SpaceFolderError::Unsafe(_)))
}

fn hash_of(text: &str) -> String {
    sum_of(text.as_bytes())
}

#[test]
fn a_space_has_a_plain_folder_with_an_empty_memory() {
    let bench = Bench::new();
    assert!(bench.at("files").is_dir() && !bench.at(".git").exists());
    assert_eq!(fs::read_to_string(bench.at(MEMORY)).unwrap(), "");
    let mode = fs::metadata(bench.folder.path()).unwrap().mode() & 0o777;
    assert_eq!(mode, ONLY_YOU);
    fs::write(bench.at(MEMORY), "Fridays").unwrap();
    bench.folder.create().unwrap();
    assert_eq!(bench.folder.memory().unwrap().text, "Fridays");
    let spaces = bench.dir.join("spaces");
    fs::create_dir(spaces.join("not-a-space")).unwrap();
    symlink(&bench.dir, spaces.join(SpaceId::made_at(2).to_string())).unwrap();
    assert_eq!(existing(&spaces).unwrap().len(), 1);
    assert!(existing(&bench.dir.join("none")).unwrap().is_empty());
}

#[test]
fn instructions_are_written_once_and_repaired_if_someone_changed_them() {
    let bench = Bench::new();
    let sync = || bench.folder.sync_instructions("# Launch\n").unwrap();
    let is = |name: &str| {
        let path = bench.at(name);
        let its = fs::metadata(&path).unwrap();
        (
            fs::read_to_string(path).unwrap(),
            its.mode() & 0o777,
            its.ino(),
        )
    };
    assert!(!sync().are_overridden);
    let (agents, claude) = (is(SHARED), is("CLAUDE.md"));
    assert_eq!((&*agents.0, agents.1), ("# Launch\n", 0o444));
    assert_eq!((&*claude.0, claude.1), ("@AGENTS.md\n", 0o444));
    sync();
    assert_eq!(
        (is(SHARED), is("CLAUDE.md")),
        (agents, claude),
        "nothing to do"
    );

    fs::set_permissions(bench.at(SHARED), fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(bench.at(SHARED), "# Lunch!\n").unwrap();
    bench.links("CLAUDE.md");
    sync();
    assert_eq!((&*is(SHARED).0, is(SHARED).1), ("# Launch\n", 0o444));
    assert_eq!(
        (&*is("CLAUDE.md").0, is("CLAUDE.md").1),
        ("@AGENTS.md\n", 0o444)
    );
    bench.secret_is_untouched();
    let there = fs::read_dir(bench.folder.path()).unwrap();
    let there: BTreeSet<_> = there.map(|its| its.unwrap().file_name()).collect();
    let made = [SHARED, "CLAUDE.md", FILES, MEMORY].map(Into::into);
    assert_eq!(there, made.into());

    fs::write(bench.at(OVERRIDE), "Do something else").unwrap();
    assert!(sync().are_overridden);
}

#[test]
fn a_folder_that_is_gone_isnt_made_again() {
    let bench = Bench::new();
    fs::remove_dir_all(bench.folder.path()).unwrap();
    let gone = |result: Result<()>| matches!(result, Err(SpaceFolderError::Missing));
    assert!(gone(bench.folder.sync_instructions("# Launch\n").map(drop)));
    assert!(gone(bench.folder.memory().map(drop)));
    assert!(gone(bench.folder.write_file("a", b"a")));
    assert!(!bench.folder.path().exists() && !bench.folder.exists());
}

#[test]
fn a_link_in_place_of_a_memory_is_never_followed() {
    let bench = Bench::new();
    bench.links(MEMORY);
    assert!(is_unsafe(bench.folder.memory()));
    assert!(is_unsafe(bench.folder.snapshot(1)));
    assert!(is_unsafe(bench.folder.write_memory("x", &hash_of(""))));
    bench.secret_is_untouched();
    fs::remove_file(bench.at(MEMORY)).unwrap();
    fs::create_dir(bench.at(MEMORY)).unwrap();
    assert!(is_unsafe(bench.folder.memory()));
}

#[test]
fn a_link_in_the_files_is_never_followed() {
    let bench = Bench::new();
    bench.folder.write_file("plan/a.md", b"One").unwrap();
    bench.links("files/link");
    assert!(is_unsafe(bench.folder.read_files("link")));
    assert!(is_unsafe(bench.folder.write_file("link", b"x")));
    let above = bench.at("files/above");
    symlink(&bench.dir, &above).unwrap();
    assert!(is_unsafe(bench.folder.read_files("above/secret")));
    assert!(is_unsafe(bench.folder.write_file("above/secret", b"x")));
    assert!(is_unsafe(bench.folder.remove_file("above/secret")));
    let listed = bench.folder.read_files("").unwrap();
    let SpaceFiles::Folder { entries } = listed else {
        panic!("it's a folder");
    };
    let names: Vec<_> = entries.iter().map(|its| &*its.name).collect();
    assert_eq!(names, ["plan"], "a link isn't listed");
    bench.folder.remove_file("link").unwrap();
    bench.folder.remove_file("above").unwrap();
    bench.secret_is_untouched();

    fs::remove_dir_all(bench.at("files")).unwrap();
    symlink(&bench.dir, bench.at("files")).unwrap();
    assert!(is_unsafe(bench.folder.read_files("")));
    assert!(is_unsafe(bench.folder.read_files("secret")));
    assert!(is_unsafe(bench.folder.write_file("new", b"x")));
    assert!(!bench.dir.join("new").exists());

    let root = bench.folder.path().to_owned();
    fs::remove_dir_all(&root).unwrap();
    symlink(&bench.dir, &root).unwrap();
    assert!(is_unsafe(bench.folder.memory()));
    assert!(!bench.folder.exists());
}

#[test]
fn a_pipe_in_place_of_a_file_doesnt_hold_anything_up() {
    let bench = Bench::new();
    let made = std::process::Command::new("mkfifo")
        .arg(bench.at("files/pipe"))
        .status();
    assert!(made.unwrap().success());
    assert!(is_unsafe(bench.folder.read_files("pipe")));
    assert!(is_unsafe(bench.folder.write_file("pipe", b"x")));
}

#[test]
fn a_file_is_only_reached_inside_the_spaces_files() {
    let bench = Bench::new();
    let is_bad = |path: &str| {
        let is_bad = |result: Result<()>| matches!(result, Err(SpaceFolderError::BadPath));
        is_bad(bench.folder.write_file(path, b"x")) && is_bad(bench.folder.remove_file(path))
    };
    for path in [
        "",
        "/",
        "/etc/passwd",
        "../MEMORY.md",
        "a/../b",
        "a//b",
        "./a",
        "a\0b",
    ] {
        assert!(is_bad(path), "{path:?}");
    }
    assert!(is_bad(&["a"; MAX_DEPTH + 1].join("/")));
    let too_large = vec![0; MAX_FILE_BYTES + 1];
    let refused = bench.folder.write_file("big", &too_large);
    assert!(matches!(refused, Err(SpaceFolderError::TooLarge)));
    assert!(!bench.at("files/big").exists());
}

#[test]
fn a_file_is_written_read_replaced_and_removed() {
    let bench = Bench::new();
    let read = |path: &str| bench.folder.read_files(path);
    for text in ["One", "Two"] {
        bench
            .folder
            .write_file("plan/a.md", text.as_bytes())
            .unwrap();
        let SpaceFiles::File {
            bytes,
            content_hash,
            ..
        } = read("plan/a.md").unwrap()
        else {
            panic!("it's a file");
        };
        assert_eq!((bytes.0, content_hash), (text.into(), hash_of(text)));
    }
    assert_eq!(fs::read_dir(bench.at("files/plan")).unwrap().count(), 1);
    let SpaceFiles::Folder { entries } = read("plan").unwrap() else {
        panic!("it's a folder");
    };
    assert_eq!((&*entries[0].name, entries[0].bytes), ("a.md", 3));
    bench.folder.remove_file("plan").unwrap();
    bench.folder.remove_file("plan/a.md").unwrap();
    assert!(matches!(read("plan"), Err(SpaceFolderError::NoFile)));
}

#[test]
fn a_memory_changes_only_from_what_you_saw() {
    let bench = Bench::new();
    let write = |text: &str, saw: &str| bench.folder.write_memory(text, &hash_of(saw));
    assert_eq!(write("One", "").unwrap().content_hash, hash_of("One"));
    assert!(matches!(write("Two", ""), Err(SpaceFolderError::Changed)));
    assert_eq!(write("One", "").unwrap().text, "One", "it's saved already");
    fs::remove_file(bench.at(MEMORY)).unwrap();
    assert_eq!(write("Two", "").unwrap().text, "Two");
    let too_large = "a".repeat(MAX_MEMORY_BYTES + 1);
    assert!(matches!(
        write(&too_large, "Two"),
        Err(SpaceFolderError::MemoryTooLarge)
    ));
    fs::write(bench.at(MEMORY), &too_large).unwrap();
    assert!(matches!(
        write("Three", &too_large),
        Err(SpaceFolderError::TooLargeToEdit)
    ));
}

#[test]
fn a_large_memory_is_cut_off_and_says_so_with_the_hash_of_all_of_it() {
    let bench = Bench::new();
    let exact = "a".repeat(MAX_SNAPSHOT_BYTES);
    fs::write(bench.at(MEMORY), &exact).unwrap();
    let its = bench.folder.snapshot(7).unwrap();
    assert!(!its.oversized && its.text == exact && its.observed_at_ms == 7);
    let large = format!("a{}", "é".repeat(MAX_SNAPSHOT_BYTES / 2));
    fs::write(bench.at(MEMORY), &large).unwrap();
    let its = bench.folder.snapshot(8).unwrap();
    assert!(its.oversized && its.text.len() <= MAX_SNAPSHOT_BYTES);
    assert!(large.starts_with(&its.text), "no half character is left");
    assert_eq!(its.content_hash, hash_of(&large));
    let live = bench.folder.memory().unwrap();
    assert!(live.is_live && !live.oversized && live.text == large);
}

#[test]
fn a_deleted_space_leaves_nothing_and_takes_nothing_along() {
    let bench = Bench::new();
    bench.folder.sync_instructions("# Launch\n").unwrap();
    bench.folder.write_file("plan/a.md", b"One").unwrap();
    symlink(&bench.dir, bench.at("files/out")).unwrap();
    let locked = fs::Permissions::from_mode(0o500);
    fs::set_permissions(bench.at("files/plan"), locked).unwrap();
    bench.folder.delete().unwrap();
    assert!(!bench.folder.path().exists());
    bench.secret_is_untouched();
    bench.folder.delete().unwrap();

    symlink(&bench.dir, bench.folder.path()).unwrap();
    bench.folder.delete().unwrap();
    bench.secret_is_untouched();
    assert!(fs::symlink_metadata(bench.folder.path()).is_err());
}

#[test]
fn an_agent_reads_who_it_is_and_what_the_person_set() {
    let [api, web, gone] = [1, 2, 3].map(ProjectId::made_at);
    let inputs = SpaceInputs {
        name: "Launch\n# Not a heading".into(),
        linked_projects: [api, web, gone].into(),
        brief: "\nShip it.\n\n".into(),
        inputs_rev: 3,
    };
    let names = [(web, "web".to_owned()), (api, "api\nserver".to_owned())];
    let text = render_agents_md(&inputs, &names.into());
    assert!(text.starts_with("# Launch # Not a heading\n\n"), "{text}");
    for part in [
        "## How to reply",
        "## What runs where",
        "## Running subthreads",
        "## Workspace",
        "MEMORY.md",
        "files/",
        "meh_spaces",
        "space_context",
        "space_file_read",
        "space_update",
        "file_show",
        "html_show",
        "meh_artifacts",
        "belong to this Space automatically",
        "artifact_open",
        "artifact_state",
        "project_list",
        "thread_start",
        "without `project`",
        "Manage subthreads as topics",
        "thread_send",
        "archive: true",
        "thread_adopt",
        "thread_answer",
        "thread_read",
        "thread_update",
        "user_ask",
    ] {
        assert!(text.contains(part), "{part}");
    }
    assert!(!text.contains("writing artifacts to `files/`"), "{text}");
    let ends = "\n## Linked projects\n\n- api server\n- web\n\n## Brief\n\nShip it.\n";
    assert!(text.ends_with(ends), "{text}");
    let bare = render_agents_md(&SpaceInputs::default(), &Default::default());
    for part in [
        "## How to reply",
        "## What runs where",
        "## Running subthreads",
        "## Workspace",
        "**Chat subthreads:** call `thread_start` without `project`",
    ] {
        assert!(bare.contains(part), "{part}\n{bare}");
    }
    assert!(!bare.contains("## Linked projects"), "{bare}");
    assert!(!bare.contains("## Brief"), "{bare}");
}
