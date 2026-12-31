use super::*;
use crate::{
    Core, Keep, While,
    workflows::{sidebar::move_sidebar_item, threads::pin_thread},
};
use meh_link::api::{
    SidebarItem, SidebarOrder, SidebarSection,
    members::{RemoveDevice, ReplaceDevice},
    sidebar_order::MoveSidebarItem,
    threads::PinThread,
};
use serde_json::json;
use std::slice;

fn thread(number: u64) -> ThreadId {
    format!("{number:026}").parse().unwrap()
}

fn pins<const N: usize>(numbers: [u64; N]) -> [SidebarItem; N] {
    numbers.map(|number| SidebarItem::Thread(thread(number)))
}

fn ordered<const N: usize>(numbers: [u64; N]) -> SidebarOrder {
    let mut order = SidebarOrder::default();
    order.0.insert(SidebarSection::Pinned, pins(numbers).into());
    order
}

impl Home {
    fn with_pinned() -> Self {
        let mut home = Self::new();
        home.start.id = thread(1);
        home.has(&home.near, &home.three_pinned());
        home
    }

    fn three_pinned(&self) -> Vec<(ThreadId, Summary)> {
        let each = (1..=4).map(|number| {
            let mut its = self.its();
            its.pinned = number < 4;
            (thread(number), its)
        });
        each.collect()
    }

    fn moves(&self, moved: u64, before: Option<u64>) -> Result<()> {
        self.moves_as(self.someone(), moved, before)
    }

    fn moves_as(&self, caller: Caller, moved: u64, before: Option<u64>) -> Result<()> {
        let asked = MoveSidebarItem {
            item: SidebarItem::Thread(thread(moved)),
            before: before.map(|number| SidebarItem::Thread(thread(number))),
        };
        at_once(move_sidebar_item(self.gateway.clone(), caller, asked))
    }

    fn sets_pinned(&self, number: u64, pinned: bool) -> Result<()> {
        let thread = thread(number);
        let asked = PinThread { thread, pinned };
        at_once(pin_thread(self.gateway.clone(), self.someone(), asked))
    }

    fn starts_with_order(&mut self, section: &str, items: &Value) {
        let database = Connection::open(self.bench.database()).unwrap();
        let sql = "REPLACE INTO kept (kind, id, held) VALUES ('sidebar_order', ?1, ?2)";
        let row = [section, &items.to_string()];
        assert_eq!(database.execute(sql, row).unwrap(), 1);
        self.gateway = self.bench.opened_again();
    }

    fn order(&self) -> SidebarOrder {
        self.gateway.index().sidebar_order.unwrap()
    }

    fn pinned(&self) -> Vec<SidebarItem> {
        self.gateway
            .index()
            .sidebar_items_in(SidebarSection::Pinned)
    }

    fn has_it_after_a_restart(&self) -> bool {
        let kept = self.bench.opened_again().index().sidebar_order;
        kept.as_ref() == Some(&self.order())
    }

    fn owed_to(&self, on: DeviceId) -> usize {
        let owed = |core: &mut Core| threads::changes_on(&core.view(), on).len();
        self.gateway.with(owed)
    }
}

#[tokio::test]
async fn moves_from_two_apps_both_count_and_are_there_after_a_restart() {
    let home = Home::with_pinned();
    assert_eq!(home.order(), SidebarOrder::default());
    assert_eq!(home.pinned(), pins([3, 2, 1]), "as before anyone moved");
    home.is_off();
    assert!(home.bench.refused_at_each_write(|| home.moves(1, Some(3))) > 0);
    let phone = Laptop::joins(&home.gateway).id;
    let caller = home.gateway.lets_in(phone, &[Scope::Operate]).unwrap();
    home.moves_as(caller, 3, None).unwrap();
    assert_eq!(home.order(), ordered([1, 2, 3]));
    assert_eq!(home.pinned(), pins([1, 2, 3]));
    assert!(home.has_it_after_a_restart());
    assert_eq!(
        home.owed_to(home.near.id),
        0,
        "its device has no part in it"
    );

    let audited = home.bench.audited();
    let last = format!("moved \"{}\" in the sidebar", home.its().title);
    assert_eq!(audited.last(), Some(&last));
    home.moves(3, None).unwrap();
    assert_eq!(home.bench.audited(), audited, "it was there already");
}

#[tokio::test]
async fn a_move_to_a_place_that_is_gone_is_refused() {
    let home = Home::with_pinned();
    let before = home.bench.everything();
    for (moved, anchor) in [
        (4, Some(4)),
        (4, None),
        (1, Some(4)),
        (1, Some(9)),
        (9, None),
    ] {
        assert_eq!(kind(home.moves(moved, anchor)), RpcErrorKind::Other);
    }
    assert_eq!(home.bench.everything(), before);
}

#[tokio::test]
async fn a_move_that_arrives_after_an_unpin_is_refused_and_doesnt_pin_again() {
    let home = Home::with_pinned();
    home.is_off();
    home.moves(1, Some(3)).unwrap();
    home.sets_pinned(1, false).unwrap();
    let before = home.bench.everything();
    for anchor in [None, Some(1), Some(3)] {
        assert_eq!(kind(home.moves(1, anchor)), RpcErrorKind::Other);
    }
    assert_eq!(home.bench.everything(), before);
    assert_eq!(home.pinned(), pins([3, 2]));
}

#[tokio::test]
async fn a_thread_goes_straight_to_its_place_in_every_app_and_straight_out_of_it() {
    let home = Home::with_pinned();
    home.is_off();
    home.moves(1, Some(3)).unwrap();
    let (mut index, mut news) = home.gateway.news();
    let mut shown_since = || {
        let mut shown = vec![index.sidebar_items_in(SidebarSection::Pinned)];
        while let Ok((_, news)) = news.try_recv() {
            index.apply(news);
            shown.push(index.sidebar_items_in(SidebarSection::Pinned));
        }
        shown.dedup();
        shown
    };
    let all = pins([1, 3, 2]).to_vec();
    assert_eq!(shown_since(), slice::from_ref(&all));
    home.sets_pinned(2, false).unwrap();
    let without = pins([1, 3]).to_vec();
    assert_eq!(shown_since(), [all, without.clone()]);
    home.moves(3, Some(1)).unwrap();
    let moved = pins([3, 1]).to_vec();
    assert_eq!(shown_since(), [without, moved.clone()]);
    home.sets_pinned(2, true).unwrap();
    let pinned = pins([2, 3, 1]).to_vec();
    assert_eq!(shown_since(), [moved, pinned.clone()]);
    soon(home.deletes()).await.unwrap();
    assert_eq!(shown_since(), [pinned, pins([2, 3]).to_vec()]);
}

#[tokio::test]
async fn an_order_an_older_mehd_left_behind_is_rebuilt_from_whats_pinned() {
    let mut home = Home::with_pinned();
    home.is_off();
    home.starts_with_order("pinned", &json!(pins([1, 4, 9, 2])));
    assert_eq!(home.order(), ordered([3, 1, 2]));
    assert_eq!(home.pinned(), pins([3, 1, 2]));
    home.sets_pinned(4, true).unwrap();
    assert_eq!(home.order(), ordered([4, 3, 1, 2]), "it's a new pin");
    assert!(home.has_it_after_a_restart());

    for number in 1..=4 {
        home.sets_pinned(number, false).unwrap();
    }
    home.starts_with_order("pinned", &json!(pins([2])));
    assert_eq!(home.order(), SidebarOrder::default());
    home.sets_pinned(2, true).unwrap();
    home.sets_pinned(1, true).unwrap();
    assert_eq!(home.pinned(), pins([2, 1]));
    assert!(home.has_it_after_a_restart(), "nobody chose one");
}

#[tokio::test]
async fn an_order_from_a_later_mehd_is_used_without_what_this_one_doesnt_know() {
    let mut home = Home::with_pinned();
    let page = json!({"page": {"extension": "coverage"}});
    home.starts_with_order("pages", &json!([page]));
    let [one, two, three] = pins([1, 2, 3]);
    home.starts_with_order("pinned", &json!([one, page, three, two]));
    assert_eq!(home.order(), ordered([1, 3, 2]));
    home.moves(2, Some(3)).unwrap();
    assert_eq!(home.order(), ordered([1, 2, 3]));
    assert!(home.has_it_after_a_restart());
    let database = Connection::open(home.bench.database()).unwrap();
    let sql = "SELECT held FROM kept WHERE kind = 'sidebar_order' AND id = 'pages'";
    let pages: String = database.query_row(sql, [], |row| row.get(0)).unwrap();
    assert_eq!(
        pages,
        json!([page]).to_string(),
        "it's still there after an update"
    );
}

#[tokio::test]
async fn the_order_has_only_whats_pinned_and_a_new_pin_goes_first() {
    let home = Home::with_pinned();
    home.moves(1, Some(3)).unwrap();
    home.is_off();
    home.sets_pinned(3, false).unwrap();
    assert_eq!(home.order(), ordered([1, 2]));
    home.sets_pinned(4, true).unwrap();
    home.sets_pinned(3, true).unwrap();
    assert_eq!(home.order(), ordered([3, 4, 1, 2]));
    assert_eq!(home.pinned(), pins([3, 4, 1, 2]));

    soon(home.archives()).await.unwrap();
    let is_archived = |home: &Home| home.listed().summary.archived.is_some();
    assert!(is_archived(&home));
    assert_eq!(home.order(), ordered([3, 4, 1, 2]));
    soon(home.restores(thread(1))).await.unwrap();
    assert!(!is_archived(&home));
    assert_eq!(home.pinned(), pins([3, 4, 1, 2]));

    soon(home.deletes()).await.unwrap();
    assert_eq!(home.order(), ordered([3, 4, 2]));
    assert!(home.has_it_after_a_restart());
    for number in [3, 4, 2] {
        home.sets_pinned(number, false).unwrap();
    }
    assert_eq!(home.order(), SidebarOrder::default());
    home.sets_pinned(2, true).unwrap();
    home.sets_pinned(3, true).unwrap();
    assert_eq!(home.order(), SidebarOrder::default(), "nobody chose one");
    assert_eq!(home.pinned(), pins([3, 2]));
}

#[tokio::test]
async fn threads_keep_their_place_on_a_new_device_and_lose_it_with_a_removed_one() {
    let home = Home::with_pinned();
    home.moves(1, Some(3)).unwrap();
    let (old, device) = (home.near.id, home.far.id);
    let replaced = home.gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.replace(&ReplaceDevice { device, old })
        })
    });
    replaced.unwrap();
    assert_eq!(home.listed().worker, device);
    assert_eq!(home.pinned(), pins([1, 3, 2]));
    assert_eq!(home.order(), ordered([1, 3, 2]));
    home.gateway.set(RemoveDevice { device }).unwrap();
    assert!(home.gateway.index().threads.is_empty());
    assert_eq!(home.order(), SidebarOrder::default());
    assert!(home.has_it_after_a_restart());
}
