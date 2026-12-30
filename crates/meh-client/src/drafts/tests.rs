use super::*;
use meh_testing::TestDir;

const NOW: u64 = 1_797_300_000_000;
const DAY: u64 = 24 * 60 * 60 * 1000;

fn nothing_older() -> Result<Vec<(Of, String)>, String> {
    Ok(vec![])
}

fn open(home: &TestDir) -> Drafts {
    open_after(home, None)
}

fn open_after(home: &TestDir, sent: Option<&Origin>) -> Drafts {
    Drafts::open(&folder(home), nothing_older, sent, NOW).unwrap()
}

fn on_disk(home: &TestDir) -> usize {
    let files = |at: PathBuf| {
        let all = fs::read_dir(at).unwrap().flatten();
        all.filter(|it| it.path().is_file()).count()
    };
    files(folder(home)) + files(folder(home).join("files"))
}

fn a_thread() -> Of {
    Of::Thread(ThreadId::made_at(1))
}

fn attach(drafts: &mut Drafts, of: &Of, name: &str, bytes: &[u8]) -> FileId {
    let brings = Brings::Bytes(bytes.to_vec());
    let file = drafts.keeper().keep(name, brings, NOW).unwrap();
    let id = file.file.id;
    drafts.attaches(of, file, NOW);
    id
}

fn names(drafts: &Drafts, of: &Of) -> Vec<String> {
    let all = drafts.attached(of).iter();
    all.map(|file| file.name.clone()).collect()
}

fn its_file(home: &TestDir) -> PathBuf {
    let all = fs::read_dir(folder(home)).unwrap().flatten();
    let mut all = all.map(|it| it.path()).filter(|path| path.is_file());
    let file = all.next().expect("a box has a file");
    assert_eq!(all.next(), None);
    file
}

fn crashes(drafts: Drafts) {
    drafts.flush();
    std::mem::forget(drafts);
}

#[test]
fn words_and_files_are_there_after_a_crash() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let comment = Of::Field {
        thread: ThreadId::made_at(1),
        on: "pull-request".into(),
    };
    drafts.types(&Of::New, "Half a thought", NOW);
    attach(&mut drafts, &Of::New, "Photo.PNG", b"\x89PNG");
    drafts.types(&comment, "Nit", NOW);
    crashes(drafts);
    let drafts = open(&home);
    assert_eq!(drafts.text(&Of::New), "Half a thought");
    assert_eq!(drafts.text(&comment), "Nit");
    let [photo] = drafts.attached(&Of::New) else {
        panic!("there's one");
    };
    assert_eq!(photo.read().unwrap(), b"\x89PNG");
    assert!(photo.path().unwrap().ends_with(format!("{}.png", photo.id)));
}

#[test]
fn whats_emptied_leaves_nothing_behind() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let of = a_thread();
    drafts.types(&of, "Never mind", NOW);
    let file = attach(&mut drafts, &of, "notes.md", b"# Notes");
    drafts.flush();
    assert_eq!(on_disk(&home), 2);
    assert!(drafts.detaches(&of, file, NOW));
    drafts.types(&of, "  ", NOW);
    assert_eq!(drafts.text(&of), "  ", "the box still has them");
    drafts.flush();
    assert_eq!(on_disk(&home), 0);
}

fn sends(drafts: &mut Drafts, of: &Of, text: &str, files: &[FileId], is_kept: bool) -> Origin {
    let origin = drafts.written(of, text, files).unwrap().origin;
    drafts.takes(origin.clone(), is_kept, NOW + 1);
    origin.unwrap()
}

#[test]
fn whats_sent_goes_and_whats_beside_it_stays() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let of = a_thread();
    drafts.types(&of, "Go on\n\nAnd then?", NOW);
    let one = attach(&mut drafts, &of, "one.txt", b"1");
    attach(&mut drafts, &of, "two.txt", b"2");
    let written = drafts.written(&of, "Go on", &[one]).unwrap();
    assert_eq!(written.content, [Block::text("Go on")]);
    assert_eq!(written.files.len(), 1);
    assert_eq!(written.files[0].id, one);
    drafts.takes(written.origin, true, NOW);
    assert_eq!(drafts.text(&of), "And then?");
    crashes(drafts);
    let drafts = open(&home);
    assert_eq!(drafts.text(&of), "And then?");
    assert_eq!(names(&drafts, &of), ["two.txt"]);
    assert_eq!(on_disk(&home), 2);
}

#[test]
fn after_a_crash_whats_in_the_outbox_isnt_offered_and_the_rest_is() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let of = a_thread();
    drafts.types(&of, "Fix", NOW);
    let one = attach(&mut drafts, &of, "one.txt", b"1");
    attach(&mut drafts, &of, "two.txt", b"2");
    drafts.flush();
    let file = its_file(&home);
    let before = fs::read(&file).unwrap();
    drafts.types(&of, "Fix it", NOW);
    let sent = drafts.written(&of, "Fix it", &[one]).unwrap().origin;
    drop(drafts);
    fs::write(&file, before).unwrap();
    let drafts = open_after(&home, sent.as_ref());
    assert_eq!(drafts.text(&of), "");
    assert_eq!(names(&drafts, &of), ["two.txt"]);
    assert_eq!(on_disk(&home), 2);
    let two = drafts.attached(&of)[0].id;
    let sent = drafts.written(&of, "", &[two]).unwrap().origin;
    drop(drafts);
    assert_eq!(open_after(&home, sent.as_ref()).of(&of), None);
    assert_eq!(on_disk(&home), 0);
}

#[test]
fn it_stays_on_disk_until_the_outbox_has_it_there() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let of = a_thread();
    drafts.types(&of, "First\n\nSecond", NOW);
    let sent = sends(&mut drafts, &of, "First", &[], false);
    assert_eq!(drafts.text(&of), "Second");
    drafts.lets_go(&BTreeSet::from([sent.draft()]));
    assert!(drafts.has_left());
    assert_eq!(on_disk(&home), 1);
    std::mem::forget(drafts);
    let mut drafts = open(&home);
    assert_eq!(drafts.text(&of), "First\n\nSecond");
    sends(&mut drafts, &of, "First\n\nSecond", &[], false);
    assert!(drafts.has_left());
    drafts.lets_go(&BTreeSet::new());
    assert_eq!(on_disk(&home), 0);
}

#[test]
fn only_words_that_are_in_it_are_taken() {
    let mut drafts = Drafts::memory();
    let of = a_thread();
    drafts.types(&of, "Half a thought", NOW);
    assert_eq!(
        drafts.typed(&of, "Yes"),
        None,
        "it came from somewhere else"
    );
    let sent = drafts.typed(&of, "Half a thought");
    drafts.types(&of, "", NOW);
    drafts.types(&of, "Another", NOW);
    drafts.takes(sent, true, NOW);
    assert_eq!(drafts.text(&of), "Another");
}

#[test]
fn whats_typed_again_right_after_it_was_emptied_is_kept() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    for text in ["Hello", " ", " world", "", "again"] {
        drafts.types(&Of::New, text, NOW);
    }
    crashes(drafts);
    assert_eq!(open(&home).text(&Of::New), "again");
    assert_eq!(on_disk(&home), 1);
}

#[test]
fn what_comes_back_goes_above_whats_typed() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    drafts.types(&Of::New, "Second", NOW);
    attach(&mut drafts, &Of::New, "two.txt", b"2");
    let content = [
        attachments::block("one.png", b"\x89PNG".into()),
        Block::text("First"),
    ];
    drafts
        .puts_back(&Of::New, "First", &content, None, NOW)
        .unwrap();
    std::mem::forget(drafts);
    let drafts = open(&home);
    assert_eq!(drafts.text(&Of::New), "First\n\nSecond");
    assert_eq!(names(&drafts, &Of::New), ["one.png", "two.txt"]);
}

#[test]
fn an_older_apps_words_move_in_once() {
    let home = TestDir::new();
    let of = a_thread();
    let older = || {
        Ok(vec![
            (of.clone(), "Kept".to_owned()),
            (Of::New, " ".to_owned()),
            (Of::New, "One window".to_owned()),
            (Of::New, "Another window".to_owned()),
        ])
    };
    let at = folder(&home);
    fs::write(at.with_extension("new"), b"half a drafts.json").unwrap();
    let mut drafts = Drafts::open(&at, older, None, NOW).unwrap();
    assert_eq!(drafts.text(&Of::New), "One window\n\nAnother window");
    assert_eq!(drafts.text(&of), "Kept");
    let sent = drafts.typed(&of, "Kept");
    drafts.takes(sent, true, NOW);
    drop(drafts);
    let drafts = Drafts::open(&at, older, None, NOW).unwrap();
    assert_eq!(drafts.text(&of), "", "it was sent since");
}

#[test]
fn an_older_app_that_cant_hand_over_is_asked_again() {
    let home = TestDir::new();
    let at = folder(&home);
    let refuses = || Err("No space left".to_owned());
    let failed = Drafts::open(&at, refuses, None, NOW).err();
    assert_eq!(failed.as_deref(), Some("No space left"));
    let older = || Ok(vec![(Of::New, "Kept".to_owned())]);
    let drafts = Drafts::open(&at, older, None, NOW).unwrap();
    assert_eq!(drafts.text(&Of::New), "Kept");
}

#[test]
fn it_says_once_that_it_cant_save_and_tries_again() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let at = folder(&home);
    fs::remove_dir_all(&at).unwrap();
    fs::write(&at, b"in the way").unwrap();
    drafts.types(&Of::New, "Still here", NOW);
    drafts.flush();
    assert!(drafts.couldnt_save().is_some());
    drafts.flush();
    assert_eq!(drafts.couldnt_save(), None);
    fs::remove_file(&at).unwrap();
    drafts.types(&Of::New, "Still here!", NOW);
    crashes(drafts);
    assert_eq!(open(&home).text(&Of::New), "Still here!");
}

#[test]
fn a_draft_goes_with_its_thread_and_never_for_its_age_alone() {
    let mut drafts = Drafts::memory();
    let [deleted, listed, unlisted] = [1, 2, 3].map(ThreadId::made_at);
    for thread in [deleted, listed, unlisted] {
        drafts.types(&Of::Thread(thread), "Words", NOW);
    }
    drafts.is_deleted(deleted);
    assert_eq!(drafts.iter().count(), 2);
    drafts.tidy(|thread| thread == listed, NOW + 89 * DAY);
    assert_eq!(drafts.iter().count(), 2);
    drafts.tidy(|thread| thread == listed, NOW + 91 * DAY);
    let left: Vec<_> = drafts.iter().map(|(of, _)| of.clone()).collect();
    assert_eq!(left, [Of::Thread(listed)]);
}

#[test]
fn a_file_the_phone_brings_is_moved_and_a_half_one_isnt_offered() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let brought = home.join("picked.mov");
    fs::write(&brought, b"film").unwrap();
    let brings = Brings::File(brought.clone());
    let file = drafts.keeper().keep("clip.mov", brings, NOW).unwrap();
    drafts.attaches(&Of::New, file, NOW);
    assert!(!brought.exists());
    let path = drafts.attached(&Of::New)[0].path().unwrap().to_owned();
    assert_eq!(fs::read(&path).unwrap(), b"film");
    crashes(drafts);
    fs::write(&path, b"fi").unwrap();
    assert_eq!(names(&open(&home), &Of::New), Vec::<String>::new());
}

#[test]
fn a_mock_deletes_the_file_it_was_brought_once_its_gone() {
    let home = TestDir::new();
    let brought = home.join("picked.txt");
    fs::write(&brought, b"1").unwrap();
    let mut drafts = Drafts::memory();
    let brings = Brings::File(brought.clone());
    let file = drafts.keeper().keep("one.txt", brings, NOW).unwrap();
    let id = file.file.id;
    drafts.attaches(&Of::New, file, NOW);
    assert_eq!(drafts.attached(&Of::New)[0].path(), Some(&*brought));
    assert!(brought.exists());
    drafts.detaches(&Of::New, id, NOW);
    assert!(!brought.exists());
}

#[test]
fn a_folder_that_took_the_place_of_a_file_is_never_deleted() {
    let home = TestDir::new();
    let brought = home.join("picked");
    fs::write(&brought, b"1").unwrap();
    let brings = Brings::File(brought.clone());
    let file = Drafts::memory().keeper().keep("picked", brings, NOW);
    fs::remove_file(&brought).unwrap();
    fs::create_dir(&brought).unwrap();
    fs::write(brought.join("theirs.txt"), b"2").unwrap();
    drop(file.unwrap());
    assert!(brought.join("theirs.txt").exists());
}

#[test]
fn a_crash_halfway_through_sending_doubles_nothing() {
    for is_kept in [true, false] {
        let home = TestDir::new();
        let mut drafts = open(&home);
        let of = a_thread();
        drafts.types(&of, "First\n\nSecond", NOW);
        attach(&mut drafts, &of, "one.txt", b"1");
        drafts.flush();
        let path = its_file(&home);
        let whole = std::fs::read(&path).unwrap();
        let sent = sends(&mut drafts, &of, "First", &[], is_kept);
        drafts.flush();
        drop(drafts);
        std::fs::write(&path, whole).unwrap();
        let drafts = open_after(&home, is_kept.then_some(&sent));
        let left = match is_kept {
            true => "Second",
            false => "First\n\nSecond",
        };
        assert_eq!(drafts.text(&of), left);
        assert_eq!(names(&drafts, &of), ["one.txt"]);
    }
}

#[test]
fn a_message_never_goes_without_a_file_it_should_have() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let of = a_thread();
    let gone = attach(&mut drafts, &of, "one.txt", b"1");
    drafts.detaches(&of, gone, NOW);
    assert!(drafts.written(&of, "", &[gone]).is_err());
    let folder = home.join("a folder");
    std::fs::create_dir(&folder).unwrap();
    let kept = drafts
        .keeper()
        .keep("a folder", Brings::File(folder.clone()), NOW);
    assert!(kept.is_err() && folder.exists());
}

#[test]
fn whats_left_of_a_draft_joins_the_rest_even_if_it_ends_alike() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let of = a_thread();
    drafts.types(&of, "Done\n\none", NOW);
    drafts.flush();
    sends(&mut drafts, &of, "Done", &[], false);
    crashes(drafts);
    assert_eq!(open(&home).text(&of), "Done\n\none");
}

#[test]
fn a_file_that_arrives_after_everything_was_forgotten_goes_too() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let brings = Brings::Bytes(b"private".to_vec());
    let late = drafts.keeper().keep("late.txt", brings, NOW).unwrap();
    assert_eq!(on_disk(&home), 1);
    drafts.forget_all();
    drafts.attaches(&Of::New, late, NOW);
    assert!(drafts.attached(&Of::New).is_empty());
    assert_eq!(on_disk(&home), 0);
    attach(&mut drafts, &Of::New, "next.txt", b"1");
    assert_eq!(names(&drafts, &Of::New), ["next.txt"]);
}

#[test]
fn while_nothing_can_be_saved_nothing_is_taken_back_and_unpairing_deletes_it_all() {
    let home = TestDir::new();
    let at = folder(&home);
    fs::create_dir_all(&at).unwrap();
    fs::write(at.join("old.json"), b"private").unwrap();
    let mut drafts = Drafts::only_here(&at, "No space left".into());
    assert_eq!(drafts.couldnt_save().as_deref(), Some("No space left"));
    let back = drafts.puts_back(&Of::New, "First", &[], None, NOW);
    assert_eq!(back.unwrap_err(), "No space left");
    drafts.types(&Of::New, "Still here", NOW);
    assert_eq!(drafts.text(&Of::New), "Still here");
    drafts.forget_all();
    assert!(!at.exists(), "it needs no room to start over");
    drafts.types(&Of::New, "For the next gateway", NOW);
    crashes(drafts);
    assert_eq!(open(&home).text(&Of::New), "For the next gateway");
}

#[test]
fn unpairing_deletes_what_cant_be_read_too() {
    let home = TestDir::new();
    drop(open(&home));
    fs::write(folder(&home).join("new.json"), b"from a newer app").unwrap();
    fs::write(folder(&home).join("files/left.txt"), b"private").unwrap();
    let mut drafts = open(&home);
    assert_eq!(on_disk(&home), 2, "a newer app may read them");
    drafts.forget_all();
    assert_eq!(on_disk(&home), 0);
}

#[cfg(unix)]
#[test]
fn a_draft_the_disk_doesnt_give_is_never_written_over() {
    use std::os::unix::fs::PermissionsExt as _;
    let home = TestDir::new();
    let mut drafts = open(&home);
    drafts.types(&Of::New, "Kept", NOW);
    attach(&mut drafts, &Of::New, "one.txt", b"1");
    drop(drafts);
    let at = folder(&home);
    let allow = |it: &Path, mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(it, mode).unwrap();
    };
    for (it, refuses) in [
        (its_file(&home), 0o000),
        (at.clone(), 0o300),
        (at.join("files"), 0o000),
    ] {
        let before = fs::metadata(&it).unwrap().permissions().mode();
        allow(&it, refuses);
        assert!(Drafts::open(&at, nothing_older, None, NOW).is_err());
        allow(&it, before);
        let drafts = open(&home);
        assert_eq!(drafts.text(&Of::New), "Kept");
        assert_eq!(names(&drafts, &Of::New), ["one.txt"]);
    }
}

#[test]
fn what_comes_back_unsent_is_there_once() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let of = a_thread();
    drafts.types(&of, "First\n\nSecond", NOW);
    let sent = sends(&mut drafts, &of, "First", &[], false);
    let returned = Returned {
        back: Back::Message(MessageId::made_at(1)),
        draft: Some(sent.draft()),
    };
    drafts
        .puts_back(&of, "First", &[], Some(returned), NOW)
        .unwrap();
    assert!(!drafts.has_left());
    std::mem::forget(drafts);
    assert_eq!(open(&home).text(&of), "First\n\nSecond");
}

#[test]
fn whats_left_after_sending_is_saved_once_the_disk_can() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let of = a_thread();
    drafts.types(&of, "First\n\nSecond", NOW);
    attach(&mut drafts, &of, "one.txt", b"1");
    drafts.flush();
    let at = its_file(&home);
    let whole = fs::read(&at).unwrap();
    fs::remove_file(&at).unwrap();
    fs::create_dir(&at).unwrap();
    let sent = sends(&mut drafts, &of, "First", &[], true);
    assert_eq!(drafts.text(&of), "Second");
    drafts.flush();
    assert!(at.is_dir(), "the disk can't yet");
    fs::remove_dir(&at).unwrap();
    crashes(drafts);
    assert_eq!(open(&home).text(&of), "Second");
    fs::write(&at, whole).unwrap();
    let drafts = open_after(&home, Some(&sent));
    assert_eq!(drafts.text(&of), "Second");
    assert_eq!(names(&drafts, &of), ["one.txt"]);
}

#[test]
fn only_what_was_posted_leaves_its_draft() {
    let mut drafts = Drafts::memory();
    let of = a_thread();
    drafts.types(&of, "Yes", NOW);
    let said = drafts.says(&of, "Yes").unwrap();
    drafts.types(&of, "Yes, but rename it", NOW);
    assert!(!drafts.has_said(&said, NOW));
    drafts.types(&of, "", NOW);
    drafts.types(&of, "Yes", NOW);
    assert!(!drafts.has_said(&said, NOW), "it was typed again");
    let said = drafts.says(&of, "Yes").unwrap();
    drafts.types(&of, "Yes\n\nAnd this", NOW);
    assert!(drafts.has_said(&said, NOW));
    assert_eq!(drafts.text(&of), "And this");
}

#[test]
fn a_note_on_a_screen_takes_its_words_and_brings_what_it_is_about() {
    let mut drafts = Drafts::memory();
    let thread = ThreadId::made_at(1);
    drafts.types(&Of::note(thread), "Make it blue", 1);
    let things = ["button \"Buy\"\nIn the page".to_owned()];
    let sent = drafts.noted(thread, &things, "Make it blue");
    assert_eq!(sent.content.len(), 2);
    assert_eq!(sent.content[1], Block::text("Make it blue"));
    drafts.takes(sent.origin, true, 2);
    assert_eq!(drafts.text(&Of::note(thread)), "");
    assert_eq!(drafts.iter().count(), 0);
}

#[test]
fn a_draft_from_before_that_was_marked_as_a_goal_says_so_in_its_text() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let of = a_thread();
    drafts.types(&of, "Yes\n\nAll tests pass", NOW);
    let answer = drafts.typed(&of, "Yes");
    let all = drafts.typed(&of, "Yes\n\nAll tests pass");
    drafts.flush();
    drop(drafts);
    let file = its_file(&home);
    let mut before: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    before["is_goal"] = true.into();
    let left = [
        (None, "/goal Yes\n\nAll tests pass"),
        (answer, "/goal All tests pass"),
        (all, ""),
    ];
    for (sent, text) in left {
        fs::write(&file, before.to_string()).unwrap();
        let drafts = open_after(&home, sent.as_ref());
        assert_eq!(drafts.text(&of), text);
        drop(drafts);
        assert_eq!(open(&home).text(&of), text, "only once");
    }
}

#[test]
fn prompt_source_and_needs_project_live_on_shared_new_draft_and_discard_removes_file() {
    let home = TestDir::new();
    let mut drafts = open(&home);
    let source = meh_link::shared::PromptSource {
        extension: "sentry".parse().unwrap(),
        installation: Some("1-0".into()),
        account_since_ms: Some(10),
        source: "org/api".into(),
    };
    attach(&mut drafts, &Of::New, "old.txt", b"old");
    let stale = drafts
        .keeper()
        .keep("stale.txt", Brings::Bytes(b"late".to_vec()), NOW + 1)
        .unwrap();
    let stale_path = stale.file.path().unwrap().to_path_buf();
    assert!(stale_path.exists());
    stale.discard();
    assert!(!stale_path.exists());

    assert!(drafts.replace_prompt("Investigate", Some(source.clone()), true, NOW + 2));
    assert_eq!(drafts.text(&Of::New), "Investigate");
    assert!(drafts.attached(&Of::New).is_empty());
    assert_eq!(drafts.prompt_source(&Of::New), Some(&source));
    assert!(drafts.needs_project());
    drafts.flush();
    drop(drafts);

    let mut reopened = open(&home);
    assert_eq!(reopened.prompt_source(&Of::New), Some(&source));
    assert!(reopened.needs_project());

    assert!(reopened.clear_needs_project(NOW + 3));
    assert!(!reopened.needs_project());
    assert_eq!(reopened.prompt_source(&Of::New), Some(&source));

    let sent = sends(&mut reopened, &Of::New, "Investigate", &[], true);
    assert_eq!(sent.of, Of::New);
    assert_eq!(reopened.prompt_source(&Of::New), None);
    assert!(!reopened.needs_project());

    reopened.replace_prompt("Again", Some(source.clone()), true, NOW + 4);
    reopened.types(&Of::New, "   ", NOW + 5);
    assert_eq!(reopened.prompt_source(&Of::New), None);
    assert!(!reopened.needs_project());

    reopened.replace_prompt("Again", Some(source), true, NOW + 6);
    reopened.clear_prompt_source(&Of::New, NOW + 7);
    assert_eq!(reopened.prompt_source(&Of::New), None);
    assert!(!reopened.needs_project());
}

#[test]
fn reply_to_persists_survives_sending_recovery_and_clears_on_send() {
    let home = TestDir::new();
    let thread = ThreadId::made_at(42);
    let of = Of::Thread(thread);
    let reply = meh_proto::event::ReplyTo::message(
        MessageId::made_at(7),
        11,
        "quoted snippet".into(),
        true,
    );
    let mut drafts = open(&home);
    assert!(drafts.set_reply_to(&of, Some(reply.clone()), NOW + 1));
    assert_eq!(drafts.reply_to(&of), Some(&reply));
    drafts.flush();
    drop(drafts);

    let mut reopened = open(&home);
    assert_eq!(reopened.reply_to(&of), Some(&reply));
    reopened.types(&of, "My follow-up", NOW + 2);

    let written = reopened.written(&of, "My follow-up", &[]).unwrap();
    assert_eq!(written.reply_to, Some(reply.clone()));
    let origin = written.origin.clone().unwrap();
    reopened.takes(written.origin, false, NOW + 3);
    assert_eq!(reopened.reply_to(&of), None);
    assert_eq!(reopened.text(&of), "");
    crashes(reopened);

    let recovered = open_after(&home, None);
    assert_eq!(recovered.text(&of), "My follow-up");
    assert_eq!(recovered.reply_to(&of), Some(&reply));
    drop(recovered);

    let mut sent = open(&home);
    sent.types(&of, "Sent it", NOW + 4);
    sent.set_reply_to(&of, Some(reply.clone()), NOW + 5);
    let written = sent.written(&of, "Sent it", &[]).unwrap();
    sent.takes(written.origin, true, NOW + 6);
    assert_eq!(sent.reply_to(&of), None);
    sent.flush();
    drop(sent);

    let after = open_after(&home, Some(&origin));
    assert_eq!(after.reply_to(&of), None);
}

#[test]
fn reply_snapshot_attaches_cleans_up_prepends_and_never_sticks_to_newer_reply() {
    let home = TestDir::new();
    let thread = ThreadId::made_at(43);
    let of = Of::Thread(thread);
    let area = meh_proto::event::ReplyTo::block(
        meh_proto::shown_item::ShownItemRef { seq: 5, index: 0 },
        "chart.png".into(),
        Some(meh_proto::event::ReplyPart::Area {
            x: 1000,
            y: 2000,
            width: 3000,
            height: 2500,
        }),
        String::new(),
    );
    let mut drafts = open(&home);
    assert!(drafts.set_reply_to_with_snapshot(
        &of,
        Some(area.clone()),
        Some(b"\x89PNG-snap-1".to_vec()),
        NOW + 1,
    ));
    assert!(drafts.reply_to(&of).unwrap().has_snapshot);
    let first_snap = drafts.reply_snapshot(&of).unwrap().clone();
    assert!(drafts.attached(&of).is_empty());

    let user_file = attach(&mut drafts, &of, "extra.txt", b"hello");
    let written = drafts.written(&of, "fix this", &[user_file]).unwrap();
    assert_eq!(written.files.len(), 2);
    assert_eq!(written.files[0].id, first_snap.id);
    assert_eq!(written.files[1].id, user_file);
    assert!(written.reply_to.as_ref().unwrap().has_snapshot);

    drafts.takes(written.origin, false, NOW + 2);
    assert_eq!(drafts.reply_to(&of), None);
    assert_eq!(drafts.reply_snapshot(&of), None);

    let newer = meh_proto::event::ReplyTo::message(
        MessageId::made_at(9),
        20,
        "newer message".into(),
        false,
    );
    drafts.set_reply_to(&of, Some(newer.clone()), NOW + 3);
    crashes(drafts);

    let recovered = open_after(&home, None);
    assert_eq!(recovered.reply_to(&of), Some(&newer));
    assert_eq!(recovered.reply_snapshot(&of), None);
    drop(recovered);

    let mut clean = open(&home);
    clean.set_reply_to_with_snapshot(&of, Some(area), Some(b"\x89PNG-snap-2".to_vec()), NOW + 4);
    let snap2_path = clean
        .reply_snapshot(&of)
        .unwrap()
        .path()
        .unwrap()
        .to_path_buf();
    assert!(snap2_path.exists());
    clean.set_reply_to(&of, None, NOW + 5);
    clean.flush();
    assert!(!snap2_path.exists());
}

#[test]
fn reply_snapshot_survives_restart_and_jpeg_keeps_extension() {
    let home = TestDir::new();
    let thread = ThreadId::made_at(44);
    let of = Of::Thread(thread);
    let area = meh_proto::event::ReplyTo::block(
        meh_proto::shown_item::ShownItemRef { seq: 6, index: 0 },
        "photo.jpg".into(),
        Some(meh_proto::event::ReplyPart::Spot { x: 4000, y: 5000 }),
        String::new(),
    );
    let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
    let mut drafts = open(&home);
    drafts.set_reply_to_with_snapshot(&of, Some(area.clone()), Some(jpeg.clone()), NOW + 1);
    let saved_path = drafts
        .reply_snapshot(&of)
        .unwrap()
        .path()
        .unwrap()
        .to_path_buf();
    assert!(saved_path.to_string_lossy().ends_with(".jpg"));
    drafts.flush();
    drop(drafts);

    let reopened = open(&home);
    let snap = reopened.reply_snapshot(&of).expect("snapshot restored");
    assert_eq!(snap.read().unwrap(), jpeg);
    assert!(reopened.reply_to(&of).unwrap().has_snapshot);
    assert!(saved_path.exists());
    drop(reopened);

    fs::remove_file(&saved_path).unwrap();
    let missing = open(&home);
    assert_eq!(missing.reply_snapshot(&of), None);
    assert!(!missing.reply_to(&of).unwrap().has_snapshot);
}
