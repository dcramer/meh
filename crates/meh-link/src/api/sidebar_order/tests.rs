use super::*;
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    thread::ThreadTarget,
};
use serde_json::json;

fn thread(number: u64) -> ThreadId {
    format!("{number:026}").parse().unwrap()
}

fn pin(number: u64) -> SidebarItem {
    SidebarItem::Thread(thread(number))
}

fn space_id(number: u64) -> SpaceId {
    format!("{number:026}").parse().unwrap()
}

fn space(number: u64) -> SidebarItem {
    SidebarItem::Space(space_id(number))
}

fn pins(numbers: &[u64]) -> Vec<SidebarItem> {
    numbers.iter().copied().map(pin).collect()
}

fn spaces(numbers: &[u64]) -> Vec<SidebarItem> {
    numbers.iter().copied().map(space).collect()
}

fn order(pinned: &[u64], spaces_: &[u64]) -> SidebarOrder {
    let sections = [
        (SidebarSection::Pinned, pins(pinned)),
        (SidebarSection::Spaces, spaces(spaces_)),
    ];
    SidebarOrder(sections.into())
}

fn listed(target: impl Into<ThreadTarget>, pinned: bool) -> Listed {
    let mut summary = meh_testing::thread_summary("Fix it", ProfileId::made_at(1), 0);
    summary.pinned = pinned;
    Listed::new(DeviceId::made_at(1), target, summary)
}

fn index() -> Index {
    let project = ProjectId::made_at(1);
    let mut index = Index {
        sidebar_order: Some(SidebarOrder::default()),
        ..Index::default()
    };
    for number in 1..=3 {
        index.threads.insert(thread(number), listed(project, true));
    }
    index.threads.insert(thread(4), listed(project, false));
    for (number, space) in [(5, 8), (6, 7)] {
        let space = space_id(space);
        index.threads.insert(thread(number), listed(space, false));
        let its = json!({"thread_id": thread(number), "owner_device_id": DeviceId::made_at(1),
            "name": "Garden"});
        let its = serde_json::from_value(its).unwrap();
        index.spaces.insert(space, its);
    }
    index
}

fn order_after(
    index: &Index,
    item: SidebarItem,
    before: Option<SidebarItem>,
) -> Result<SidebarOrder, &'static str> {
    MoveSidebarItem { item, before }.order_after(index)
}

fn moves(index: &mut Index, item: SidebarItem, before: Option<SidebarItem>) {
    index.sidebar_order = Some(order_after(index, item, before).unwrap());
}

fn pinned_in(index: &Index) -> Vec<SidebarItem> {
    index.sidebar_items_in(SidebarSection::Pinned)
}

fn spaces_in(index: &Index) -> Vec<SidebarItem> {
    index.sidebar_items_in(SidebarSection::Spaces)
}

#[test]
fn items_go_before_another_or_last_in_their_own_section() {
    let mut index = index();
    assert_eq!(pinned_in(&index), pins(&[3, 2, 1]), "newest first");
    assert_eq!(spaces_in(&index), spaces(&[7, 8]), "the oldest first");
    moves(&mut index, pin(1), Some(pin(3)));
    assert_eq!(pinned_in(&index), pins(&[1, 3, 2]));
    moves(&mut index, pin(1), Some(pin(2)));
    assert_eq!(pinned_in(&index), pins(&[3, 1, 2]));
    moves(&mut index, pin(3), None);
    assert_eq!(pinned_in(&index), pins(&[1, 2, 3]));
    assert_eq!(index.sidebar_order, Some(order(&[1, 2, 3], &[])));
    moves(&mut index, space(8), Some(space(7)));
    assert_eq!(spaces_in(&index), spaces(&[8, 7]));
    assert_eq!(pinned_in(&index), pins(&[1, 2, 3]));
}

#[test]
fn a_move_to_where_it_is_already_changes_nothing() {
    let mut index = index();
    for (item, before) in [
        (pin(3), Some(pin(2))),
        (pin(3), Some(pin(3))),
        (pin(1), None),
        (space(7), Some(space(8))),
    ] {
        let after = order_after(&index, item, before);
        assert_eq!(after, Ok(SidebarOrder::default()), "{item:?}");
    }
    moves(&mut index, pin(1), Some(pin(3)));
    let once = index.sidebar_order.clone();
    moves(&mut index, pin(1), Some(pin(3)));
    assert_eq!(index.sidebar_order, once);
}

#[test]
fn what_isnt_in_a_section_cant_be_moved_and_a_place_that_isnt_there_is_refused() {
    let index = index();
    for (item, anchor) in [
        (pin(1), pin(4)),
        (pin(1), pin(9)),
        (pin(1), space(7)),
        (space(7), pin(1)),
    ] {
        let refused = order_after(&index, item, Some(anchor));
        assert_eq!(refused, Err(ANCHOR_IS_GONE), "{item:?} before {anchor:?}");
    }
    for item in [pin(4), pin(5), pin(9), space(9)] {
        for before in [None, Some(pin(2)), Some(item)] {
            let refused = order_after(&index, item, before);
            assert_eq!(refused, Err(ITEM_IS_GONE), "{item:?}");
        }
    }
}

#[test]
fn what_left_a_section_has_no_place_in_it_and_what_is_new_gets_one() {
    let mut index = index();
    index.sidebar_order = Some(order(&[9, 1, 4, 2], &[9, 8]));
    assert_eq!(pinned_in(&index), pins(&[3, 1, 2]));
    assert_eq!(spaces_in(&index), spaces(&[8, 7]));
    let after = order_after(&index, pin(2), Some(pin(1))).unwrap();
    assert_eq!(after, order(&[3, 2, 1], &[9, 8]), "only in its own section");

    let mut its = SidebarOrder::default();
    its.update(pin(1), Some(SidebarSection::Pinned));
    its.update(space(8), Some(SidebarSection::Spaces));
    assert_eq!(its, SidebarOrder::default(), "nobody chose an order");
    its = order(&[1, 2], &[8]);
    its.update(pin(3), Some(SidebarSection::Pinned));
    its.update(space(7), Some(SidebarSection::Spaces));
    its.update(pin(2), Some(SidebarSection::Pinned));
    let new = order(&[3, 1, 2], &[8, 7]);
    assert_eq!(its, new, "a new pin goes first, and a new space last");
    for gone in [pin(1), pin(2), pin(3), space(8)] {
        its.update(gone, None);
    }
    assert_eq!(its, order(&[], &[7]));
}

#[test]
fn a_space_that_hasnt_begun_has_a_place_like_any_other() {
    let mut index = index();
    let begun = index.threads.remove(&thread(5)).unwrap();
    assert_eq!(spaces_in(&index), spaces(&[7, 8]));
    moves(&mut index, space(8), Some(space(7)));
    assert_eq!(spaces_in(&index), spaces(&[8, 7]));
    index.threads.insert(thread(5), begun);
    index.sidebar_order = Some(index.rebuilt_sidebar_order());
    assert_eq!(spaces_in(&index), spaces(&[8, 7]), "it began");
}

#[test]
fn a_rebuilt_order_has_what_is_in_each_section_and_stays_empty_if_nobody_chose_one() {
    let mut index = index();
    assert_eq!(index.rebuilt_sidebar_order(), SidebarOrder::default());
    index.sidebar_order = Some(order(&[1, 4, 9, 2], &[]));
    assert_eq!(index.rebuilt_sidebar_order(), order(&[3, 1, 2], &[]));
}

#[test]
fn kinds_and_sections_from_a_later_version_are_left_out_of_an_order_and_refused_in_a_move() {
    let page = json!({"page": {"extension": "coverage"}});
    let said = json!({
        "pinned": [{"thread": thread(1)}, page, {"thread": thread(2)}],
        "spaces": [page],
        "pages": [page, {"thread": thread(3)}],
    });
    let read = meh_proto::compat_serde::lenient(|| serde_json::from_value(said));
    let read: SidebarOrder = read.unwrap();
    assert_eq!(read, order(&[1, 2], &[]));
    let written = json!({"pinned": [{"thread": thread(1)}, {"thread": thread(2)}], "spaces": []});
    assert_eq!(serde_json::to_value(&read).unwrap(), written);

    let one = json!({"thread": thread(1)});
    let asks = |asked| serde_json::from_value::<MoveSidebarItem>(asked);
    let last = asks(json!({"item": one, "before": null})).unwrap();
    assert_eq!((last.item, last.before), (pin(1), None));
    for (asked, why) in [
        (
            json!({"item": page, "before": null}),
            "unknown variant `page`",
        ),
        (
            json!({"item": one, "before": page}),
            "unknown variant `page`",
        ),
        (json!({"item": one, "after": one}), "missing field `before`"),
    ] {
        let refused = asks(asked).unwrap_err().to_string();
        assert!(refused.contains(why), "{refused}");
    }
}

#[test]
fn a_section_the_gateway_doesnt_name_stays_out_of_its_order() {
    let mut index = index();
    let only_pinned = SidebarOrder([(SidebarSection::Pinned, pins(&[1]))].into());
    index.sidebar_order = Some(only_pinned.clone());
    let mut its = only_pinned.clone();
    its.update(space(7), Some(SidebarSection::Spaces));
    assert_eq!(its, only_pinned);
}
