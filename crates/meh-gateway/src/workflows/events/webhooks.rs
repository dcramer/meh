use crate::{
    Core, Result, View,
    components::webhooks::{Answer, Delivery, Purpose},
};
use meh_link::shared::ToolOwner;
use std::collections::BTreeSet;

pub fn webhook_purposes(_: &View) -> BTreeSet<Purpose> {
    BTreeSet::new()
}

pub fn note_webhook_outage(_: &mut Core, _: Option<u64>) -> Result<()> {
    Ok(())
}

pub fn schedule_webhook_renewals(_: &mut View) {}

pub fn receive_webhook(_: &mut Core, _: ToolOwner, _: &str, _: &Delivery) -> Result<Answer> {
    Ok(Answer::status(410))
}
