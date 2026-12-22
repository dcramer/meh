use super::*;
use crate::gateway::{
    Keep, While,
    bench::{Bench, summary},
    shared::finished::Finished,
};
use crate::now_ms;
use meh_link::api::notifications::{FinishedUpdate, Happened, Updated};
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

fn page_of(bench: &Bench, after: Option<&str>) -> (Vec<String>, Option<String>) {
    let page = page(&bench.gateway.core().view(), after, 2).unwrap();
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
        let page = page(&core.view(), None, 50).unwrap();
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
            let what = Updated::Skills {
                repository: repository.into(),
            };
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
        let page = page(&view, after, limit).unwrap();
        (page.items.len(), page.updates.len(), page.next)
    };
    let (threads, updates, next) = of(None, 1);
    assert_eq!((threads, updates), (0, 1));
    let (threads, updates, next) = of(next.as_deref(), 2);
    assert_eq!((threads, updates, next.as_deref()), (1, 1, Some("b")));
    assert_eq!(of(next.as_deref(), 2), (1, 0, None));
}
