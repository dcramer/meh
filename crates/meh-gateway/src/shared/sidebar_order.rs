use crate::{
    Result, Step,
    base::{
        db::Stored,
        stored_values::{ValueKind, load_all, set},
    },
};
use meh_link::api::{News, SidebarItem, SidebarOrder, SidebarSection};
use meh_proto::compat_serde::lenient;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn load(db: &Connection) -> Stored<SidebarOrder> {
    let stored: BTreeMap<String, Vec<Value>> = load_all(db, ValueKind::SidebarOrder)?;
    let known = lenient(|| serde_json::from_value(json!(stored)));
    let SidebarOrder(known) = known.unwrap_or_default();
    let mut order = SidebarOrder::default();
    order.0.extend(known);
    Ok(order)
}

fn current(step: &Step) -> SidebarOrder {
    let staged = step.staged::<SidebarOrder>();
    let order = staged.or(step.index().sidebar_order.as_ref());
    order.cloned().unwrap_or_default()
}

pub fn set_order(step: &mut Step, order: SidebarOrder) -> Result<()> {
    let before = current(step);
    if order == before {
        return Ok(());
    }
    for (section, items) in &order.0 {
        if before.0.get(section) != Some(items) {
            let items = Some(items).filter(|items| !items.is_empty());
            set(step.tx(), ValueKind::SidebarOrder, section, items)?;
        }
    }
    step.stage(order.clone());
    step.show(News::SidebarOrder { order });
    Ok(())
}

pub fn update(step: &mut Step, item: SidebarItem, now_in: Option<SidebarSection>) -> Result<()> {
    let mut order = current(step);
    order.update(item, now_in);
    set_order(step, order)
}

pub fn rebuild(step: &mut Step) -> Result<()> {
    let order = step.index().rebuilt_sidebar_order();
    set_order(step, order)
}
