use super::*;
use crate::gateway::{Keep, While, bench::Bench};
use meh_link::api::notifications::Happened;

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
