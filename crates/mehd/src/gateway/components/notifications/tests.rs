use super::*;
use crate::gateway::{
    Keep, While,
    bench::{Bench, summary},
    shared::finished::Finished,
};
use crate::now_ms;
use meh_link::{
    api::{
        mismatches::{FoundMismatch, Mismatch, NumberedMismatch, Was},
        notifications::{FinishedUpdate, Happened, Updated},
    },
    shared::{Skills, SkillsFrom},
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
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, |step| {
        for (id, at_ms) in rows {
            store::put(step.tx(), &read_at(id, *at_ms))?;
        }
        Ok(())
    })
    .unwrap();
    drop(core);
    bench
}

fn asked(after: Option<&str>) -> ListNotifications {
    ListNotifications {
        after: after.map(str::to_owned),
        limit: None,
        mismatches: true,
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
    assert_eq!(page_of(&bench, None), (owned(["d", "c"]), Some("c".into())));
    assert_eq!(page_of(&bench, Some("c")), (owned(["b", "a"]), None));
}

#[test]
fn whats_older_than_a_month_goes_and_so_does_what_comes_after_the_newest() {
    let day_ms = 24 * HOUR_MS;
    let ago = |days| crate::now_ms() - days * day_ms;
    let bench = having(&[("old", ago(31)), ("new", ago(12))]);
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, drop_old)
        .unwrap();
    drop(core);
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
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, puts).unwrap();
    drop(core);
    let again = bench.opened_again();
    let unread = || again.index().notifications.unread.len();
    assert_eq!(unread(), 2);
    let mut core = again.core();
    core.save(While::ItsTheGateway, Keep::Soon, drop_old)
        .unwrap();
    drop(core);
    assert_eq!(unread(), 1);

    let bench = having(&[("a", 1), ("b", 2), ("c", 3)]);
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, |step| {
        Ok(store::drop_old(step.tx(), 0, 1)?)
    })
    .unwrap();
    drop(core);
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
            let from = SkillsFrom::Repository(repository.into());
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
    let (threads, updates, next) = of(None, 1);
    assert_eq!((threads, updates), (0, 1));
    let (threads, updates, next) = of(next.as_deref(), 2);
    assert_eq!((threads, updates, next.as_deref()), (1, 1, Some("b")));
    assert_eq!(of(next.as_deref(), 2), (1, 0, None));
}

fn acme() -> SkillsFrom {
    SkillsFrom::Repository("acme/skills".into())
}

fn knowing_acme() -> Bench {
    let bench = Bench::new();
    let mut core = bench.gateway.core();
    let adds = |step: &mut Step| {
        step.edit(|state| {
            state.skills.insert("acme/skills".into(), Skills::default());
            Ok(())
        })
    };
    core.save(While::ItsTheGateway, Keep::Soon, adds).unwrap();
    drop(core);
    bench
}

fn files(name: &str, all: &[(&str, Was)]) -> Mismatch {
    let all = all.iter().map(|(path, was)| ((*path).to_owned(), *was));
    Mismatch::of_files(acme(), name, all)
}

fn finds(bench: &Bench, on: DeviceId, number: u64, what: Mismatch) -> Vec<FoundMismatch> {
    let mut core = bench.gateway.core();
    let found = vec![NumberedMismatch { number, what }];
    let saves = |step: &mut Step| found_on(step, on, found);
    core.save(While::ItMoves, Keep::ForSure, saves).unwrap();
    page(&core.view(), &asked(None), 50).unwrap().mismatches
}

#[test]
fn whats_found_is_one_line_an_hour_for_each_skill_and_device() {
    let bench = knowing_acme();
    let [atlas, forge] = [1, 2].map(DeviceId::made_at);
    let changed = files("ship", &[("a.md", Was::Changed)]);
    let first = finds(&bench, atlas, 5, changed.clone());
    assert_eq!((first.len(), first[0].on), (1, atlas));
    assert_eq!(first[0].what, changed);
    let index = bench.gateway.index();
    assert!(index.notifications.unread.is_empty());
    assert!(index.notifications.updated_ms >= first[0].at_ms);

    let missing = files("ship", &[("b.sh", Was::Missing)]);
    let joined = finds(&bench, atlas, 6, missing);
    assert_eq!((joined.len(), &joined[0].id), (1, &first[0].id));
    let both = files("ship", &[("a.md", Was::Changed), ("b.sh", Was::Missing)]);
    assert_eq!(joined[0].what, both);
    assert_eq!(finds(&bench, forge, 5, changed.clone()).len(), 2);
    let another = files("test", &[("a.md", Was::Changed)]);
    assert_eq!(finds(&bench, atlas, 7, another).len(), 3);
    let copy = Mismatch::Copy {
        from: acme(),
        name: None,
    };
    assert_eq!(finds(&bench, atlas, 8, copy).len(), 4);

    let an_hour_ago = |step: &mut Step| {
        let earlier = format!("$.began_ms', json_extract(row, '$.began_ms') - {HOUR_MS}");
        let all = format!("UPDATE notifications SET row = json_set(row, '{earlier})");
        step.tx().execute(&all, []).unwrap();
        Ok(())
    };
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, an_hour_ago)
        .unwrap();
    drop(core);
    let later = finds(&bench, atlas, 9, changed);
    assert_eq!(later.len(), 5, "however often it came back since");
}

#[test]
fn whats_told_twice_stays_cleared_and_whats_new_shows() {
    let bench = knowing_acme();
    let atlas = DeviceId::made_at(1);
    let changed = || files("ship", &[("a.md", Was::Changed)]);
    assert_eq!(finds(&bench, atlas, 5, changed()).len(), 1);
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::Soon, clear).unwrap();
    drop(core);
    assert!(finds(&bench, atlas, 5, changed()).is_empty());
    assert_eq!(finds(&bench, atlas, 6, changed()).len(), 1, "at once");
}

#[test]
fn only_what_can_be_shown_is_logged_and_only_to_who_asks() {
    let bench = knowing_acme();
    let atlas = DeviceId::made_at(1);
    let unknown = Mismatch::Copy {
        from: SkillsFrom::Repository("else/where".into()),
        name: None,
    };
    let changed = &[("a.md", Was::Changed)];
    for what in [unknown, files("../ship", changed), Mismatch::Unknown] {
        assert!(finds(&bench, atlas, 5, what).is_empty());
    }
    assert_eq!(bench.gateway.index().notifications.updated_ms, 0);

    let long = format!("a\n{}", "b".repeat(300));
    let shown = finds(&bench, atlas, 5, files("ship", &[(&long, Was::Added)]));
    let Mismatch::Files { files, .. } = &shown[0].what else {
        panic!("it's about files");
    };
    let path = files.keys().next().unwrap();
    assert!(path.starts_with("a b") && path.len() == 200, "{path}");

    let core = &mut bench.gateway.core();
    let older = page(&core.view(), &ListNotifications::default(), 1).unwrap();
    assert_eq!((older.mismatches.len(), older.next), (0, None));
}
