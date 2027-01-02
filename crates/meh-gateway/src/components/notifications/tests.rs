use super::*;
use crate::now_ms;
use crate::{
    Keep, While,
    shared::{
        flags::{self, Raised},
        update_event::Finished,
    },
    test_harness::{Bench, summary},
};
use meh_link::{
    api::{
        flags::{Evidence, Flag, FlagEntry, Icon},
        mismatches::{MOST_FILES, Mismatch, NumberedMismatch, Was},
        notifications::{FinishedUpdate, Happened, Updated},
    },
    shared::{SkillOrigin, Skills},
};
use meh_proto::{
    id::{ProfileId, ProjectId, QuestionId},
    profile::Harness,
    thread::Summary,
};
use std::iter::repeat_with;

fn read_at(id: &str, at_ms: u64) -> Row {
    Row {
        rang: false,
        held_back: None,
        is: Notification {
            id: id.into(),
            thread: ThreadId::made_at(at_ms),
            at_ms,
            came_ms: at_ms,
            read_ms: Some(at_ms),
            what: Happened::Finished,
        },
    }
}

fn having(rows: &[(&str, u64)]) -> Bench {
    let bench = Bench::new();
    does(&bench, |step| {
        for (id, at_ms) in rows {
            store::put(step.tx(), &read_at(id, *at_ms))?;
        }
        Ok(())
    });
    bench
}

fn asked(after: Option<&str>) -> ListNotifications {
    ListNotifications {
        after: after.map(str::to_owned),
        limit: None,
        flags: true,
        knows_spaces: true,
        ..ListNotifications::default()
    }
}

fn page_of(bench: &Bench, after: Option<&str>) -> (Vec<String>, Option<String>) {
    let page = page(&bench.gateway.core().view(), &asked(after), 2).unwrap();
    let ids = page.items.into_iter().map(|is| is.id);
    (ids.collect(), page.next)
}

#[test]
fn a_page_says_where_the_next_one_starts_and_the_last_one_says_nothing() {
    let bench = having(&[("a", 1), ("b", 2), ("c", 2), ("d", 3)]);
    let owned = |ids: [&str; 2]| ids.map(str::to_owned).to_vec();
    assert_eq!(
        page_of(&bench, None),
        (owned(["d", "c"]), Some("2 c".into()))
    );
    assert_eq!(page_of(&bench, Some("2 c")), (owned(["b", "a"]), None));
}

#[test]
fn the_latest_about_each_thing_is_grouped_before_its_paged() {
    let bench = Bench::new();
    let [one, two] = [1, 2].map(ThreadId::made_at);
    let of = |thread, id: &str, at_ms| {
        let mut row = read_at(id, at_ms);
        row.is.thread = thread;
        row
    };
    let puts = |rows: Vec<Row>| {
        does(&bench, |step| {
            for row in &rows {
                store::put(step.tx(), row)?;
            }
            Ok(())
        });
    };
    let asked = |after: Option<String>, latest| ListNotifications {
        latest,
        ..asked(after.as_deref())
    };
    let ids = |page: &NotificationPage| -> Vec<_> {
        let items = page.items.iter();
        items.map(|is| is.id.clone()).collect()
    };
    let paged = |after, latest| page(&bench.gateway.core().view(), &asked(after, latest), 1);
    puts(vec![
        of(one, "asked", 1),
        of(two, "two", 2),
        of(one, "asked again", 3),
        of(one, "finished", 4),
    ]);
    let first = paged(None, true).unwrap();
    assert_eq!(ids(&first), ["finished"]);
    assert_eq!(first.about["finished"], one.to_string());
    let second = paged(first.next, true).unwrap();
    assert_eq!((ids(&second), second.next), (vec!["two".to_owned()], None));
    let older = page(&bench.gateway.core().view(), &asked(None, false), 50).unwrap();
    assert_eq!(ids(&older).len(), 4, "an older app gets all of them");
    assert!(older.about.is_empty());

    let mut unread = of(two, "still unread", 0);
    unread.is.read_ms = None;
    let mut coming = of(one, "about to come", now_ms());
    (coming.is.read_ms, coming.is.came_ms) = (None, now_ms() + HOUR_MS);
    does(&bench, |step| {
        put(step, unread)?;
        put(step, coming)
    });
    let all = page(&bench.gateway.core().view(), &asked(None, true), 50).unwrap();
    assert_eq!(ids(&all), ["finished", "two", "still unread"]);

    let mut signs_in = of(two, "an older sign-in", 9);
    signs_in.is.read_ms = None;
    puts(vec![signs_in]);
    let all = page(&bench.gateway.core().view(), &asked(None, true), 50).unwrap();
    assert_eq!(ids(&all), ["finished", "two", "still unread"]);
}

#[test]
fn whats_older_than_a_month_goes_and_so_does_what_comes_after_the_newest() {
    let day_ms = 24 * HOUR_MS;
    let ago = |days| crate::now_ms() - days * day_ms;
    let bench = having(&[("old", ago(31)), ("new", ago(12))]);
    does(&bench, drop_old);
    assert_eq!(page_of(&bench, None), (vec!["new".into()], None));

    let bench = Bench::new();
    let unread = |days| {
        let mut row = read_at(&format!("{days}"), ago(days));
        row.is.read_ms = None;
        row
    };
    let puts = |step: &mut Step| {
        store::put(step.tx(), &unread(31))?;
        Ok(store::put(step.tx(), &unread(12))?)
    };
    does(&bench, puts);
    let again = bench.opened_again();
    let unread = || again.index().notifications.unread.len();
    assert_eq!(unread(), 2);
    let mut core = again.core();
    core.save(While::ItsTheGateway, Keep::Soon, drop_old)
        .unwrap();
    drop(core);
    assert_eq!(unread(), 1);

    let bench = having(&[("a", 1), ("b", 2), ("c", 3)]);
    does(&bench, |step| Ok(store::drop_old(step.tx(), 0, 1)?));
    assert_eq!(page_of(&bench, None), (vec!["c".into()], None));
}

#[test]
fn a_database_that_cant_be_written_is_only_reported_when_it_starts() {
    let bench = having(&[]);
    let mut core = bench.gateway.core();
    let failing = [false, true, true, false, true];
    let said = failing.map(|is_failing| starts_to_fail(&mut core.view(), is_failing));
    assert_eq!(said, [false, true, false, false, true]);
}

#[test]
fn archiving_a_thread_drops_what_was_asked_below_it_but_not_what_asks_now() {
    for (why, drops_it) in [(Archived::ByHand, true), (Archived::ByThread, false)] {
        archives_above_a_question(why, drops_it);
    }
}

fn archives_above_a_question(why: Archived, drops_it: bool) {
    let bench = Bench::new();
    let [parent, known, new] = [1, 2, 3].map(ThreadId::made_at);
    let question = QuestionId::made_at(1);
    let turned = |thread, before: Option<&Listed>, changes: &dyn Fn(&mut Summary)| {
        let mut its = summary(ProfileId::made_at(1));
        its.last_active_ms = crate::now_ms();
        its.parent = Some(parent).filter(|parent| *parent != thread);
        its.question = its.parent.map(|_| question);
        changes(&mut its);
        Turned {
            thread,
            before: before.cloned(),
            now: Listed::new(DeviceId::made_at(2), ProjectId::made_at(1), its),
        }
    };
    let saves = |all: &[Turned]| {
        let mut core = bench.gateway.core();
        let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            for its in all {
                let (thread, listed) = (its.thread, Box::new(its.now.clone()));
                step.show(News::Thread { thread, listed });
            }
            threads_changed(step, all)
        });
        saved.unwrap();
        let view = core.view();
        let unread = &view.mine::<State>().unread;
        unread.keys().copied().collect::<Vec<_>>()
    };
    let asks = |_: &mut Summary| {};
    let before = [turned(parent, None, &asks), turned(known, None, &asks)];
    assert_eq!(saves(&before), [known]);
    let archived = |its: &mut Summary| {
        (its.archived, its.archived_at_ms) = (Some(why), Some(1));
    };
    let says_more = |its: &mut Summary| its.said = Some("Which one?".into());
    let after = [
        turned(new, None, &asks),
        turned(parent, Some(&before[0].now), &archived),
        turned(known, Some(&before[1].now), &says_more),
    ];
    let left = match drops_it {
        true => vec![new],
        false => vec![known, new],
    };
    assert_eq!(saves(&after), left);
    let mut core = bench.gateway.core();
    let kept = core.save(While::ItsTheGateway, Keep::Soon, |step| {
        load(step.tx(), DeviceKey::generate())
    });
    assert!(kept.unwrap().unread.into_keys().eq(left));
}

#[test]
fn a_finished_update_is_read_and_joins_the_others_of_its_version() {
    let bench = Bench::new();
    let [atlas, forge] = [1, 2].map(DeviceId::made_at);
    let meh = |version: &str, on| Finished {
        what: Updated::Meh,
        version: version.into(),
        on: Some(on),
    };
    let logs = |finished: &[Finished]| {
        let mut core = bench.gateway.core();
        let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            have_updated(step, finished)
        });
        saved.unwrap();
        let page = page(&core.view(), &asked(None), 50).unwrap();
        assert!(page.items.is_empty());
        page.updates
    };
    let on = |its: &FinishedUpdate| its.on.iter().copied().collect::<Vec<_>>();
    let first = logs(&[meh("0.2.0", atlas)]);
    assert_eq!((first.len(), on(&first[0])), (1, vec![atlas]));
    assert_eq!(first[0].version.as_deref(), Some("0.2.0"));
    let index = bench.gateway.index();
    assert!(index.notifications.unread.is_empty());
    assert!(index.notifications.updated_ms >= first[0].at_ms);

    let both = logs(&[meh("0.2.0", forge)]);
    assert_eq!((both.len(), on(&both[0])), (1, vec![atlas, forge]));
    assert_eq!(both[0].id, first[0].id);
    let codex = Finished {
        what: Updated::Agent {
            agent: Harness::Codex,
        },
        ..meh("0.151.0", atlas)
    };
    let apart = [meh("0.3.0", atlas), meh("0.3.1", forge), codex.clone()];
    assert_eq!(logs(&apart).len(), 4, "each version has its own line");

    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, clear).unwrap();
    let cleared = core.view().index().notifications.cleared_ms;
    let left = page(&core.view(), &asked(None), 50).unwrap().updates;
    assert_eq!(left, [], "also what was logged in the same moment");
    drop(core);
    assert!(repeat_with(now_ms).any(|now| now > cleared));
    let after = logs(&[Finished {
        on: Some(forge),
        ..codex
    }]);
    assert_eq!((after.len(), on(&after[0])), (1, vec![forge]));
}

#[test]
fn pages_go_on_past_updates_and_past_threads() {
    let bench = having(&[("a", 1), ("b", 2)]);
    let logged = |step: &mut Step| {
        for repository in ["x", "y"] {
            let from = SkillOrigin::Repository(repository.into());
            let what = Updated::Skills { from };
            let finished = Finished {
                what,
                version: "1".into(),
                on: None,
            };
            have_updated(step, &[finished])?;
        }
        Ok(())
    };
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, logged).unwrap();
    let view = core.view();
    let of = |after: Option<&str>, limit| {
        let page = page(&view, &asked(after), limit).unwrap();
        (page.items.len(), page.updates.len(), page.next)
    };
    let marks = page(&view, &asked(None), 50).unwrap().updates;
    let shown = marks.iter().any(|its| its.version.is_some());
    assert!(!shown, "a mark isn't a version anyone knows");
    let (threads, updates, next) = of(None, 1);
    assert_eq!((threads, updates), (0, 1));
    let (threads, updates, next) = of(next.as_deref(), 2);
    assert_eq!((threads, updates, next.as_deref()), (1, 1, Some("2 b")));
    assert_eq!(of(next.as_deref(), 2), (1, 0, None));
}

fn acme() -> SkillOrigin {
    SkillOrigin::Repository("acme/skills".into())
}

fn knowing_acme() -> Bench {
    let bench = Bench::new();
    does(&bench, |step| {
        step.edit(|state| {
            state.skills.insert("acme/skills".into(), Skills::default());
            Ok(())
        })
    });
    bench
}

fn files(name: &str, all: &[(&str, Was)]) -> Mismatch {
    let all = all.iter().map(|(path, was)| ((*path).to_owned(), *was));
    Mismatch::of_files(acme(), name, all)
}

fn finds(bench: &Bench, on: DeviceId, number: u64, what: Mismatch) -> Vec<FlagEntry> {
    let mut core = bench.gateway.core();
    let found = vec![NumberedMismatch { number, what }];
    let saves = |step: &mut Step| found_on(step, on, found);
    core.save(While::ItMoves, Keep::ForSure, saves).unwrap();
    drop(core);
    shown(bench, false)
}

fn shown(bench: &Bench, only_security: bool) -> Vec<FlagEntry> {
    let asked = ListNotifications {
        only_security,
        ..asked(None)
    };
    let core = &mut bench.gateway.core();
    page(&core.view(), &asked, 200).unwrap().flags
}

fn does(bench: &Bench, does: impl FnOnce(&mut Step) -> Result<()>) {
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, does).unwrap();
}

fn names(is: &FlagEntry) -> Vec<(&str, &str)> {
    let all = is.flag.evidence.iter();
    all.map(|its| (&*its.name, &*its.word)).collect()
}

#[test]
fn whats_found_is_one_unread_entry_an_hour_for_each_skill_and_device() {
    let bench = knowing_acme();
    let [atlas, forge] = [1, 2].map(DeviceId::made_at);
    let changed = files("ship", &[("a.md", Was::Changed)]);
    let first = finds(&bench, atlas, 5, changed.clone());
    assert_eq!(
        (first.len(), first[0].times, first[0].read_ms),
        (1, 1, None)
    );
    let flag = &first[0].flag;
    assert_eq!((flag.on, flag.icon), (atlas, Icon::Files));
    assert_eq!(flag.title, "The skill ship was changed");
    assert_eq!(names(&first[0]), [("a.md", "Changed")]);
    let index = bench.gateway.index();
    assert!(index.notifications.unread.is_empty(), "it's no thread's");
    assert_eq!(
        index.notifications.flags,
        [first[0].clone().without_evidence()]
    );
    assert!(index.notifications.updated_ms >= first[0].at_ms);

    let reads = |upto_ms| {
        let ids = [first[0].id.clone()];
        does(&bench, |step| read_flags(step, &ids, Some(upto_ms)));
    };
    reads(first[0].at_ms - 1);
    assert_eq!(shown(&bench, false)[0].read_ms, None, "it came since");
    reads(first[0].at_ms);
    assert!(bench.gateway.index().notifications.flags.is_empty());
    assert!(shown(&bench, false)[0].read_ms.is_some());

    let missing = files("ship", &[("b.sh", Was::Missing)]);
    let joined = finds(&bench, atlas, 6, missing);
    assert_eq!((joined.len(), &joined[0].id), (1, &first[0].id));
    assert_eq!((joined[0].times, joined[0].read_ms), (2, None), "new again");
    assert_eq!(names(&joined[0]), [("b.sh", "Missing")], "never two mixed");
    assert_eq!(finds(&bench, forge, 5, changed.clone()).len(), 2);
    let another = files("test", &[("a.md", Was::Changed)]);
    assert_eq!(finds(&bench, atlas, 7, another).len(), 3);
    let copy = Mismatch::Copy {
        from: acme(),
        name: None,
    };
    assert_eq!(finds(&bench, atlas, 8, copy).len(), 4);

    does(&bench, |step| {
        let earlier = format!("$.began_ms', json_extract(row, '$.began_ms') - {HOUR_MS}");
        let all = format!("UPDATE notifications SET row = json_set(row, '{earlier})");
        step.tx().execute(&all, []).unwrap();
        Ok(())
    });
    let later = finds(&bench, atlas, 9, changed);
    assert_eq!(later.len(), 5, "however often it came back since");
}

#[test]
fn whats_told_twice_counts_once_also_once_its_entry_is_gone() {
    let bench = knowing_acme();
    let atlas = DeviceId::made_at(1);
    let changed = || files("ship", &[("a.md", Was::Changed)]);
    assert_eq!(finds(&bench, atlas, 5, changed()).len(), 1);
    assert_eq!(finds(&bench, atlas, 5, changed())[0].times, 1);
    does(&bench, |step| {
        step.tx().execute("DELETE FROM notifications", []).unwrap();
        Ok(())
    });
    assert!(finds(&bench, atlas, 5, changed()).is_empty());
    assert_eq!(finds(&bench, atlas, 6, changed()).len(), 1);
}

#[test]
fn what_ended_another_way_is_an_entry_of_its_own() {
    let bench = knowing_acme();
    let atlas = DeviceId::made_at(1);
    let ended = |works: bool| {
        let mut its = files("ship", &[("a.md", Was::Changed)]);
        if let Mismatch::Files { was_put_back, .. } = &mut its {
            *was_put_back = works;
        }
        its
    };
    finds(&bench, atlas, 1, ended(false));
    finds(&bench, atlas, 2, ended(true));
    let all = finds(&bench, atlas, 3, ended(true));
    let said: Vec<_> = all
        .iter()
        .map(|is| (is.flag.did.as_deref(), is.times))
        .collect();
    assert_eq!(said, [(Some("Restored"), 2), (None, 1)]);
}

#[test]
fn where_a_removed_device_was_goes_from_its_entries_and_those_to_come() {
    let bench = knowing_acme();
    let device = DeviceId::made_at(1);
    let raised = |about: &str| Raised {
        about: about.to_owned(),
        goes_on: false,
        is_read: true,
        flag: Flag {
            title: about.to_owned(),
            of: None,
            did: None,
            icon: Icon::Key,
            on: device,
            thread: None,
            evidence: vec![Evidence {
                name: "192.0.2.7".into(),
                word: "Signed in".into(),
                at_ms: Some(5),
                text: vec![],
            }],
            has_more: false,
        },
    };
    does(&bench, |step| {
        has_flags(step, device, vec![raised("broken"), raised("shown")])?;
        let breaks = "UPDATE notifications SET row = 'no' WHERE thread = 'flag broken'";
        step.tx().execute(breaks, []).unwrap();
        flags::raise(step, raised("to come"))
    });
    let before = bench.gateway.index().notifications.updated_ms;
    assert_eq!(names(&shown(&bench, true)[0]).len(), 1);
    does(&bench, |step| forget_device(step, device));
    assert!(bench.gateway.index().notifications.updated_ms > before);
    does(&bench, |step| {
        let came = flags::take(step)?;
        has_flags(step, device, came)
    });
    let left = shown(&bench, true);
    let left: Vec<_> = left
        .iter()
        .map(|is| (&*is.flag.title, names(is).len()))
        .collect();
    assert_eq!(left, [("to come", 0), ("shown", 0)]);
}

#[test]
fn clearing_leaves_security_its_own_and_what_you_havent_read() {
    let bench = knowing_acme();
    let atlas = DeviceId::made_at(1);
    let its = finds(&bench, atlas, 5, files("ship", &[("a.md", Was::Changed)]));
    does(&bench, clear);
    assert_eq!(shown(&bench, false).len(), 1, "nobody has seen it");
    does(&bench, |step| {
        read_flags(step, &[its[0].id.clone()], None)?;
        clear(step)
    });
    assert_eq!(shown(&bench, false), []);
    assert_eq!(shown(&bench, true).len(), 1);
}

#[test]
fn security_has_pages_of_its_own_and_an_older_app_never_hears_of_it() {
    let bench = having(&[("a", 1), ("b", 2), ("c", 3)]);
    does(&bench, |step| {
        step.edit(|state| {
            state.skills.insert("acme/skills".into(), Skills::default());
            Ok(())
        })
    });
    let atlas = DeviceId::made_at(1);
    for (number, name) in [(1, "x"), (2, "y"), (3, "z")] {
        finds(&bench, atlas, number, files(name, &[("a", Was::Added)]));
    }
    let core = &mut bench.gateway.core();
    let mut all = vec![];
    let mut after = None;
    loop {
        let asked = ListNotifications {
            after,
            only_security: true,
            ..asked(None)
        };
        let page = page(&core.view(), &asked, 2).unwrap();
        assert!(page.items.is_empty());
        all.extend(page.flags.into_iter().map(|is| is.flag.title));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    let titles = ["z", "y", "x"].map(|name| format!("The skill {name} was changed"));
    assert_eq!(all, titles);
    let older = page(&core.view(), &ListNotifications::default(), 3).unwrap();
    assert_eq!((older.items.len(), older.flags.len()), (3, 0));
    assert_eq!(older.next, None);
}

#[test]
fn security_outlasts_the_rest_but_each_device_only_has_so_many() {
    let bench = knowing_acme();
    let [atlas, forge] = [1, 2].map(DeviceId::made_at);
    let name = |number: u64| format!("skill-{number}");
    finds(&bench, forge, 1, files("ship", &[("a", Was::Added)]));
    for number in 1..=(super::flags::MOST_OF_EACH as u64 + 2) {
        finds(
            &bench,
            atlas,
            number,
            files(&name(number), &[("a", Was::Added)]),
        );
    }
    does(&bench, |step| {
        let ages = "UPDATE notifications SET at_ms = at_ms - 90 * 24 * 60 * 60 * 1000";
        step.tx().execute(ages, []).unwrap();
        drop_old(step)
    });
    let kept = shown(&bench, true);
    let of = |device| kept.iter().filter(|is| is.flag.on == device).count();
    assert_eq!((of(atlas), of(forge)), (super::flags::MOST_OF_EACH, 1));
    let titles: BTreeSet<_> = kept.iter().map(|is| &*is.flag.title).collect();
    assert!(
        !titles.contains("The skill skill-1 was changed"),
        "the oldest"
    );
}

#[test]
fn only_what_can_be_shown_is_kept_and_never_too_much_of_it() {
    let bench = knowing_acme();
    let atlas = DeviceId::made_at(1);
    let unknown = Mismatch::Copy {
        from: SkillOrigin::Repository("else/where".into()),
        name: None,
    };
    let changed = &[("a.md", Was::Changed)];
    for what in [unknown, files("../ship", changed), Mismatch::Unknown] {
        assert!(finds(&bench, atlas, 5, what).is_empty());
    }
    assert_eq!(bench.gateway.index().notifications.updated_ms, 0);

    let path = format!("a\n{}", "b".repeat(300));
    let mut what = files("ship", &[(&path, Was::Changed), ("new.sh", Was::Added)]);
    let Mismatch::Files {
        text,
        thread,
        was_put_back,
        ..
    } = &mut what
    else {
        panic!("it's about files");
    };
    let long = format!("+ \u{1b}[31m{}", "c".repeat(1000));
    text.insert(path, vec![long; 100]);
    text.insert("new.sh".into(), vec!["+ secret".into()]);
    (*thread, *was_put_back) = (Some(ThreadId::made_at(9)), true);
    let its = finds(&bench, atlas, 6, what).remove(0).flag;
    assert_eq!(its.did.as_deref(), Some("Restored"));
    assert_eq!(its.thread, None, "that device doesn't run such a thread");
    let file = &its.evidence[0];
    assert!(file.name.starts_with("a b") && file.name.len() == 200);
    assert_eq!(file.text.len(), 20);
    let is_safe = |line: &String| line.len() == 200 && !line.contains('\u{1b}');
    assert!(file.text.iter().all(is_safe), "{:?}", file.text[0]);
    assert_eq!(its.evidence[1].text, [""; 0], "nothing of an added one");

    let many = (0..MOST_FILES + 5).map(|n| (format!("{n:02}"), Was::Changed));
    let mut what = Mismatch::of_files(acme(), "test", many.clone());
    if let Mismatch::Files { text, .. } = &mut what {
        text.extend(many.map(|(path, _)| (path, vec!["d".repeat(200); 20])));
    }
    let its = finds(&bench, atlas, 7, what).remove(0).flag;
    assert!(its.has_more && its.evidence.len() == MOST_FILES);
    let text = its.evidence.iter().flat_map(|its| &its.text);
    assert_eq!(text.map(String::len).sum::<usize>(), 8 * 1024 / 200 * 200);
}

#[tokio::test]
async fn archived_chats_in_load_and_notifications_match_the_apps_version() {
    use crate::{
        components::devices::{get_load, list_archived},
        test_harness::{Laptop, Worker, hello},
        workflows::{notifications::list_notifications, reports::has_measured},
    };
    use meh_link::{
        api::{Report, Scope, WorkerInfo, devices::GetLoad, threads::ListArchived, worker_rpc},
        shared::ChatRoom,
    };
    use meh_proto::{event::Archived, id::ChatId};
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let worker = Worker::joins(gateway, 2);
    let laptop = Laptop::joins(gateway);
    let chat = ChatId::made_at(1);
    let thread = ThreadId::made_at(2);
    bench
        .edits(|state| {
            state.chats.insert(chat, ChatRoom::default());
        })
        .unwrap();
    let mut report = hello(WorkerInfo::default(), []);
    let Report::Hello { threads, .. } = &mut report else {
        panic!()
    };
    let mut its = summary(ProfileId::made_at(3));
    its.archived = Some(Archived::ByHand);
    its.archived_at_ms = Some(1);
    its.parent = Some(ThreadId::made_at(1));
    threads.insert(thread, (chat.into(), its));
    worker.reports(gateway, report);
    does(&bench, |step| {
        let mut row = read_at("a", now_ms());
        row.is.thread = thread;
        store::put(step.tx(), &row)?;
        Ok(())
    });
    let measured = worker_rpc::Measured {
        load: Default::default(),
        moments: vec![],
        memory: [(thread, 1)].into(),
        cpu: None,
        taken: None,
        own: None,
        cleaned: None,
    };
    has_measured(&mut gateway.core(), worker.id, &measured).unwrap();
    let caller = || gateway.lets_in(laptop.id, &[Scope::Member]).unwrap();
    let device = worker.id;
    for knows_chats in [false, true] {
        let target = if knows_chats {
            chat.into()
        } else {
            chat.as_project().into()
        };
        let notifications = ListNotifications {
            knows_chats,
            ..asked(None)
        };
        let page = list_notifications(gateway.clone(), caller(), notifications)
            .await
            .unwrap();
        assert_eq!(page.not_on_the_list[&thread].target, target);
        let load = GetLoad {
            device,
            knows_spaces: true,
            knows_chats,
        };
        let load = get_load(gateway.clone(), caller(), load).await.unwrap();
        assert_eq!(load.not_on_the_list[&thread].target, target);
        let archived = ListArchived {
            device,
            which: Default::default(),
            first: Default::default(),
            words: String::new(),
            knows_spaces: true,
            knows_chats,
        };
        let archived = list_archived(gateway.clone(), caller(), archived)
            .await
            .unwrap();
        assert_eq!(archived.threads[0].target, target);
    }
}

#[tokio::test]
async fn say_what_rings_survives_a_restart_and_clears_when_device_leaves() {
    use crate::test_harness::joins;
    use meh_link::{api::Scope, pairing::DeviceKind};

    let bench = Bench::new();
    let phone = joins(&bench.gateway, 44, "iPhone", DeviceKind::Phone);
    let caller = bench.gateway.lets_in(phone, &[Scope::Read]).unwrap();
    let rings = SayWhatRings {
        needs_you: true,
        finished: false,
    };
    super::requests::say_what_rings(bench.gateway.clone(), caller, rings)
        .await
        .unwrap();

    does(&bench, |step| {
        let reloaded = super::load(step.tx(), DeviceKey::generate())?;
        assert_eq!(reloaded.rings.get(&phone), Some(&rings));
        Ok(())
    });

    does(&bench, |step| super::forget_device(step, phone));
    does(&bench, |step| {
        let after = super::load(step.tx(), DeviceKey::generate())?;
        assert!(!after.rings.contains_key(&phone));
        Ok(())
    });
}
