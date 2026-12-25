use super::*;

#[test]
fn a_picture_goes_along_with_or_without_words() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.show(thread);
    let photo = bench.attach(&thread.to_string(), "photo.jpg", &[0xff, 0xd8, 0xff]);
    let photo = &photo[0]["id"];
    bench.ask(json!({"ask": "say", "thread": thread, "text": " ", "files": [photo]}));
    let sending = bench.last_told("sending");
    let content = &sending["messages"][0]["content"];
    assert_eq!(content[0]["mime"], "image/jpeg", "{sending}");
    let message = bench.actor.board.unsent(thread)[0].id;
    let sent = bench.actor.board.outbox().get(message).expect("it's sent");
    assert_eq!(sent.content.len(), 1, "no empty words beside it");
}

#[test]
fn a_file_comes_back_with_the_words_of_a_thread_that_never_started() {
    let mut bench = bench();
    let project = bench.can_start();
    let file = bench.attach("new", "notes.md", b"hi")[0]["id"].clone();
    bench.ask(json!({"ask": "draft", "key": "new", "text": "Read this"}));
    bench.ask(json!({"ask": "start", "project": project, "text": "Read this", "files": [file]}));
    assert_eq!(bench.typed("new"), None);
    assert!(bench.actor.board.drafts().attached(&Of::New).is_empty());
    let heard = bench.heard();
    let thread = heard.last().expect("a reply")["ok"].clone();
    let thread: ThreadId = serde_json::from_value(thread).expect("a thread");
    bench.is_ready();
    bench.ask(json!({"ask": "open", "thread": thread}));
    bench.actor.flush();
    let message = bench.actor.board.unsent(thread)[0].id;
    bench.isnt_going(message);
    says(
        &mut bench,
        thread,
        json!({"call": "takeBack", "message": message}),
    );
    let heard = bench.heard();
    let back = heard.iter().find(|said| said["heard"] == "attached");
    let back = &back.expect("it's back")["attached"][0];
    assert_eq!(back["name"], "notes.md");
    let path = back["path"].as_str().expect("a path");
    assert_eq!(std::fs::read(path).expect("it's there"), b"hi");
    assert_eq!(bench.typed("new"), Some("Read this"));
}

#[test]
fn words_stay_on_disk_when_the_message_couldnt_be_kept() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.show(thread);
    let folder = outbox::folder(&bench.home);
    std::fs::write(&folder, "a file, so nothing can be kept in it").expect("a file");
    bench.say(thread, "One");
    assert_eq!(bench.typed(&thread.to_string()), None);
    let kept = bench.on_disk(&thread.to_string());
    assert_eq!(kept.as_deref(), Some("One"));
    bench.happens();
    bench.happens();
    let trouble = bench.trouble();
    assert!(
        trouble.starts_with("Couldn't keep your message"),
        "{trouble}"
    );
}

#[test]
fn an_answer_leaves_the_composer_once_the_page_sends_it_and_is_back_if_its_refused() {
    let mut bench = bench();
    let question = QuestionId::made_at(1);
    let thread = bench.thread(Some(question));
    let key = thread.to_string();
    bench.show(thread);
    let on_disk = |bench: &Bench| bench.on_disk(&key);
    bench.say(thread, "Yes");
    let replies = |said: &Value| said["js"].as_str().is_some_and(|js| js.contains("reply"));
    assert!(bench.heard().iter().any(replies));
    assert_eq!(bench.typed(&key), Some("Yes"), "the page hasn't sent it");
    let answers = json!({"call": "answer", "question": question, "text": "Yes", "typed": "Yes"});
    says(&mut bench, thread, answers);
    assert_eq!((bench.typed(&key), on_disk(&bench)), (None, None));
    let its = std::fs::read_to_string(meh_client::answers::file(&bench.home)).expect("it's kept");
    assert!(its.contains("Yes"));
    let take = json!({"heard": "take", "key": key, "words": "Yes"});
    assert!(bench.heard().contains(&take));

    bench.say(thread, "And this");
    assert!(!bench.heard().iter().any(replies), "one at a time");
    bench.happens();
    assert_eq!(bench.typed(&key), Some("And this"), "it can wait");
    bench.cant_answer(thread);
    assert_eq!(bench.typed(&key), Some("Yes\n\nAnd this"));
    assert_eq!(on_disk(&bench).as_deref(), Some("Yes\n\nAnd this"));
    let heard = bench.heard();
    let back = json!({"heard": "put_back", "key": key, "words": "Yes"});
    assert!(heard.contains(&back));
    assert!(heard.iter().any(|said| said["heard"] == "trouble"));
}

#[test]
fn a_choice_leaves_what_was_typed_in_the_composer() {
    let mut bench = bench();
    let question = QuestionId::made_at(1);
    let thread = bench.thread(Some(question));
    bench.show(thread);
    bench.say(thread, "the password is hunter2");
    let tapped = json!({"call": "answer", "question": question, "text": "Yes"});
    says(&mut bench, thread, tapped);
    let typed = bench.typed(&thread.to_string());
    assert_eq!(typed, Some("the password is hunter2"));
}

#[test]
fn a_file_picked_before_the_words_were_replaced_never_gets_in() {
    let mut bench = bench();
    let picks = |bench: &mut Bench, set: u64| {
        let path = bench.home.join("picked.txt");
        std::fs::write(&path, b"private").expect("a file");
        bench.ask(json!({
            "ask": "attach", "key": "new", "name": "picked.txt", "path": path, "set": set
        }));
        path
    };
    bench.actor.tell_drafts();
    let set = bench.actor.writing.set();
    bench.ask(json!({"ask": "draft", "key": "new", "text": "Private"}));
    bench.actor.told(Told::Refused("it was removed".into()));
    let heard = bench.heard();
    let drafts = heard.iter().rfind(|said| said["heard"] == "drafts");
    let drafts = drafts.expect("the app hears that they're gone");
    assert_eq!(drafts["drafts"], json!({}));
    assert_eq!(drafts["set"], json!(set + 1));
    let path = picks(&mut bench, set);
    assert!(!path.exists());
    bench.ask(json!({"ask": "draft", "key": "new", "text": "Private", "set": set}));
    assert!(bench.actor.board.drafts().of(&Of::New).is_none());
}

#[test]
fn a_goal_never_answers_a_question() {
    for is_typed in [true, false] {
        let mut bench = bench();
        let thread = bench.thread(Some(QuestionId::made_at(1)));
        bench.show(thread);
        if is_typed {
            bench.say(thread, "/goal All tests pass");
        } else {
            bench.ask(json!({"ask": "goal", "key": thread, "on": true}));
            bench.say(thread, "All tests pass");
        }
        let message = bench.actor.board.unsent(thread)[0].id;
        let sent = bench.actor.board.outbox().get(message).expect("it's sent");
        let goal = meh_proto::content::Block::text("/goal All tests pass");
        assert_eq!(sent.content, [goal]);
        let of = Of::Thread(thread);
        assert!(!bench.actor.board.drafts().is_goal(&of), "only once");
    }
}
