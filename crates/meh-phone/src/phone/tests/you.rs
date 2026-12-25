use super::*;

fn went_elsewhere(bench: &mut Bench, thread: ThreadId, at_ms: u64) {
    let last_here = Some(LastHere {
        thread,
        device: DeviceId::made_at(77),
        at_ms,
    });
    bench.actor.told(Told::News(News::LastHere { last_here }));
}

fn was_away(bench: &mut Bench, minutes: u64) {
    bench.ask(json!({"ask": "in_back"}));
    let kept = json!({
        "thread": bench.actor.page.thread(), "is_covered": false,
        "left_ms": now_ms() - minutes * 60_000, "used_ms": 1,
    });
    let file = last::file(&bench.home);
    std::fs::write(&file, kept.to_string()).unwrap();
    bench.actor.you.remembers(Last::load(file));
    bench.heard();
}

fn reconnects(bench: &mut Bench) {
    let index = Box::new(Index::clone(&bench.actor.board.index));
    bench.actor.told(Told::News(News::All { index }));
}

fn went_on(bench: &mut Bench) -> Option<(Value, Value)> {
    bench.flush();
    let heard = bench.heard().into_iter();
    let mut went = heard.filter(|said| said["heard"] == "went_on");
    went.next()
        .map(|said| (said["thread"].clone(), said["from"].clone()))
}

fn follows(bench: &mut Bench) -> Option<(Value, Value)> {
    reconnects(bench);
    went_on(bench)
}

fn with_two_threads() -> (Bench, ThreadId, ThreadId) {
    let mut bench = bench();
    let (own, other) = (bench.thread(None), ThreadId::made_at(5));
    let listed = bench.actor.board.index.threads[&own].clone();
    let index = &mut bench.actor.board.index;
    index.beneath(|index| index.threads.insert(other, listed));
    bench.ask(json!({"ask": "open", "thread": own}));
    bench.ask(json!({"ask": "in_front"}));
    went_elsewhere(&mut bench, other, 2);
    (bench, own, other)
}

#[test]
fn a_phone_opens_what_you_used_elsewhere_once_you_were_away_for_a_while() {
    let (mut bench, own, other) = with_two_threads();
    let went = Some((json!(other), json!(own)));
    assert_eq!(follows(&mut bench), None, "you're using it");
    was_away(&mut bench, 29);
    bench.ask(json!({"ask": "in_front"}));
    assert_eq!(follows(&mut bench), None, "you were just here");

    was_away(&mut bench, 31);
    bench.ask(json!({"ask": "in_front"}));
    assert_eq!(went_on(&mut bench), None, "its list is an old one");
    assert_eq!(follows(&mut bench), went);
    assert_eq!(follows(&mut bench), None, "once");
    bench.ask(json!({"ask": "open", "thread": other}));
    let later = Instant::now() + Duration::from_secs(60);
    assert_eq!(bench.actor.you.says_in(later), None, "it opened it itself");
    bench.ask(json!({"ask": "chose", "thread": other}));
    assert!(bench.actor.you.says_in(later).is_some(), "you did too");
    bench.ask(json!({"ask": "open", "thread": own}));

    was_away(&mut bench, 31);
    bench.ask(json!({"ask": "draft", "key": own, "text": "Half a rep"}));
    bench.ask(json!({"ask": "in_front"}));
    assert_eq!(follows(&mut bench), None, "you were writing");
}

#[test]
fn a_phone_stays_where_you_chose_to_go() {
    let (mut bench, own, other) = with_two_threads();
    let same = json!({"ask": "chose", "thread": own});
    let link = json!({"ask": "open_link", "url": format!("meh://thread/{own}")});
    for (chosen, at) in [
        (same.clone(), "a notification of the open thread"),
        (link, "a link to it"),
        (json!({"ask": "close"}), "the settings"),
        (json!({"ask": "open", "thread": other}), "another thread"),
    ] {
        bench.ask(json!({"ask": "open", "thread": own}));
        was_away(&mut bench, 31);
        bench.ask(json!({"ask": "in_front"}));
        bench.ask(chosen);
        assert_eq!(follows(&mut bench), None, "{at}");
    }

    bench.ask(json!({"ask": "open", "thread": own}));
    was_away(&mut bench, 31);
    bench.ask(same);
    bench.ask(json!({"ask": "in_front"}));
    assert_eq!(
        follows(&mut bench),
        None,
        "you tapped before it was in front"
    );

    was_away(&mut bench, 31);
    bench.ask(json!({"ask": "in_front"}));
    assert!(follows(&mut bench).is_some(), "that was the last time");

    was_away(&mut bench, 31);
    let before = now_ms() - 31 * 60_000;
    bench.actor.you.chooses(Some(own), before);
    bench.ask(json!({"ask": "in_front"}));
    assert!(follows(&mut bench).is_some(), "you never unlocked it then");
}

#[test]
fn a_screen_thats_made_again_isnt_your_choice() {
    let (mut bench, _, other) = with_two_threads();
    bench.ask(json!({"ask": "close"}));
    was_away(&mut bench, 31);
    bench.ask(json!({"ask": "in_front"}));
    bench.ask(json!({"ask": "close"}));
    assert_eq!(follows(&mut bench), Some((json!(other), Value::Null)));

    was_away(&mut bench, 31);
    bench.ask(json!({"ask": "in_front"}));
    bench.ask(json!({"ask": "chose"}));
    bench.ask(json!({"ask": "close"}));
    assert_eq!(follows(&mut bench), None, "you went to the settings");
}

#[test]
fn a_locked_phone_follows_you_once_its_unlocked() {
    let (mut bench, own, other) = with_two_threads();
    bench.ask(json!({"ask": "choose_lock", "on": true}));
    was_away(&mut bench, 31);
    bench.ask(json!({"ask": "lock"}));
    bench.ask(json!({"ask": "in_front"}));
    assert_eq!(follows(&mut bench), None);
    bench.ask(json!({"ask": "in_back"}));
    bench.ask(json!({"ask": "unlock"}));
    bench.ask(json!({"ask": "in_front"}));
    let went = Some((json!(other), json!(own)));
    assert_eq!(
        went_on(&mut bench),
        went,
        "asking for your face isn't leaving"
    );
}

#[test]
fn leaving_the_demo_brings_back_when_you_left() {
    let (mut bench, own, _) = with_two_threads();
    bench.ask(json!({"ask": "in_back"}));
    let left = bench.actor.you.last().left();
    assert!(left.is_some());
    bench.actor.enter_mock(None, "typical", true);
    assert_eq!(bench.actor.you.last().left(), None);
    bench.actor.exit_mock(None);
    assert_eq!(bench.actor.you.last().left(), left);
    assert_eq!(bench.actor.you.last().thread(), Some(own));
}

#[test]
fn a_phone_that_was_closed_opens_the_thread_it_had() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.ask(json!({"ask": "open", "thread": thread}));
    bench.ask(json!({"ask": "in_front"}));
    bench.ask(json!({"ask": "in_back"}));
    bench
        .actor
        .you
        .remembers(Last::load(last::file(&bench.home)));
    let last = |bench: &mut Bench| {
        bench.flush();
        let mut heard = bench.heard().into_iter();
        heard.find(|said| said["heard"] == "view").expect("a view")["last"].clone()
    };
    let is = json!({"thread": thread, "covered": false});
    assert_eq!(last(&mut bench), is);
    bench
        .actor
        .board
        .index
        .beneath(|index| index.threads.clear());
    let is_gone = json!({"thread": null, "covered": false});
    assert_eq!(last(&mut bench), is_gone, "a new thread, then");
    bench.actor.you.forgets();
    assert_eq!(last(&mut bench), Value::Null, "you were never here");
}

#[test]
fn a_phone_opens_a_new_thread_once_the_one_it_had_was_archived() {
    let (mut bench, own, _) = with_two_threads();
    bench
        .actor
        .told(Told::News(News::LastHere { last_here: None }));
    was_away(&mut bench, 31);
    let project = bench.actor.board.index.threads[&own].project;
    let index = &mut bench.actor.board.index;
    index.beneath(|index| {
        let shared = meh_link::shared::Project::default();
        index.state.projects.insert(project, shared);
        let summary = &mut index.threads.get_mut(&own).unwrap().summary;
        summary.archived = Some(meh_proto::event::Archived::Merged);
    });
    bench.ask(json!({"ask": "in_front"}));
    reconnects(&mut bench);
    bench.flush();
    let went = json!({"heard": "went_on", "thread": null, "project": project, "from": own});
    assert!(bench.heard().contains(&went));
    bench.ask(json!({"ask": "close"}));
    bench.ask(json!({"ask": "in_back"}));
    assert_eq!(
        bench.actor.you.last().thread(),
        None,
        "it doesn't open it again"
    );
}

#[test]
fn the_gateway_knows_when_the_phone_sleeps() {
    let mut bench = bench();
    bench.ask(json!({"ask": "in_front"}));
    assert!(bench.actor.news.is_some());
    bench.ask(json!({"ask": "falls_asleep"}));
    assert!(bench.actor.news.is_some(), "it came back in time");
    bench.ask(json!({"ask": "in_back"}));
    assert!(bench.actor.news.is_some(), "it still rings for a while");
    bench.ask(json!({"ask": "falls_asleep"}));
    assert!(bench.actor.news.is_none());
    bench.ask(json!({"ask": "in_front"}));
    assert!(bench.actor.news.is_some());
}

#[test]
fn a_thread_you_see_is_read_once_and_one_behind_the_sidebar_isnt() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.show(thread);
    let is_read = |bench: &mut Bench, seq| {
        bench.actor.board.index.beneath(|index| {
            let listed = index.threads.get_mut(&thread);
            listed.expect("it's there").summary.unread = Some(seq);
        });
        bench.flush();
        !bench.is_unread(thread)
    };
    assert!(!is_read(&mut bench, 1), "the app isn't in front");
    bench.ask(json!({"ask": "covered", "on": true}));
    bench.ask(json!({"ask": "in_front"}));
    assert!(!is_read(&mut bench, 1), "the sidebar is over it");
    bench.ask(json!({"ask": "covered", "on": false}));
    assert!(is_read(&mut bench, 1));
    assert!(is_read(&mut bench, 4), "what came since");
    bench.ask(json!({"ask": "in_back"}));
    assert!(!is_read(&mut bench, 5));
}

#[test]
fn an_open_thread_you_mark_as_unread_is_read_once_you_choose_it_beside_the_list() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    bench.actor.standing = Standing::Online;
    bench.ask(json!({"ask": "in_front"}));
    bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": "unread"}}));
    bench.flush();
    assert!(bench.is_unread(thread));
    bench.ask(json!({"ask": "chose", "thread": thread}));
    bench.flush();
    assert!(!bench.is_unread(thread));
}

#[test]
fn a_thread_you_open_before_the_phone_is_online_is_read_if_it_shows_whats_new() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    bench.actor.standing = Standing::Connecting;
    bench.ask(json!({"ask": "in_front"}));
    let mut is_read = |seq| {
        bench.actor.board.index.beneath(|index| {
            let listed = index.threads.get_mut(&thread);
            listed.expect("it's there").summary.unread = Some(seq);
        });
        bench.flush();
        !bench.is_unread(thread)
    };
    assert!(!is_read(2), "its copy doesn't have that yet");
    assert!(is_read(1));
}

#[test]
fn a_thread_you_open_before_the_phone_is_online_is_read_once_its_page_is_ready() {
    let mut bench = bench();
    let thread = bench.thread(None);
    bench.actor.board.index.beneath(|index| {
        let listed = index.threads.get_mut(&thread);
        listed.expect("it's there").summary.unread = Some(1);
    });
    bench.actor.standing = Standing::Connecting;
    bench.ask(json!({"ask": "in_front"}));
    bench.flush();
    assert!(bench.is_unread(thread));
    bench.show(thread);
    assert!(bench.actor.dirty, "it looks again");
    bench.flush();
    assert!(!bench.is_unread(thread));
}

#[test]
fn a_thread_you_marked_as_unread_stays_so_when_you_choose_another() {
    for standing in [Standing::Connecting, Standing::Online] {
        for is_beside_the_list in [true, false] {
            let mut bench = bench();
            let other = bench.thread(None);
            let left = showing(&mut bench, &json!([]));
            bench.actor.standing = standing.clone();
            bench.ask(json!({"ask": "in_front"}));
            bench.ask(json!({"ask": "covered", "on": !is_beside_the_list}));
            bench.actor.board.index.beneath(|index| {
                let listed = index.threads.get_mut(&left);
                listed.expect("it's there").summary.unread = Some(1);
            });
            bench.actor.you.leaves_unread(left);
            bench.flush();
            assert!(bench.is_unread(left));
            bench.ask(json!({"ask": "chose", "thread": other}));
            bench.ask(json!({"ask": "covered", "on": false}));
            bench.ask(json!({"ask": "open", "thread": other}));
            bench.flush();
            assert!(
                bench.is_unread(left),
                "beside the list: {is_beside_the_list}"
            );
        }
    }
}

#[test]
fn an_open_thread_you_mark_as_unread_stays_so_until_you_come_back_to_it() {
    let mut bench = bench();
    let thread = showing(&mut bench, &json!([]));
    bench.actor.standing = Standing::Online;
    bench.ask(json!({"ask": "in_front"}));
    let marks = |bench: &mut Bench, what: &str| {
        bench.ask(json!({"ask": "tell", "thread": thread, "command": {"do": what}}));
        bench.flush();
    };
    marks(&mut bench, "unread");
    assert!(bench.is_unread(thread));
    let shown = &viewed(&mut bench)["threads"][thread.to_string()];
    assert_eq!(
        shown["marks"],
        json!({"do": "read", "icon": "check-check", "words": "Mark as read"})
    );
    marks(&mut bench, "read");
    assert!(!bench.is_unread(thread));
    marks(&mut bench, "unread");
    bench.ask(json!({"ask": "covered", "on": true}));
    bench.flush();
    assert!(bench.is_unread(thread));
    bench.ask(json!({"ask": "covered", "on": false}));
    bench.flush();
    assert!(!bench.is_unread(thread));
}
