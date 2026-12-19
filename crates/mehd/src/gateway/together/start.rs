use crate::gateway::{
    Components, Result, View,
    base::Tx,
    components::{agents, connectors, skills, usage},
};
use std::path::Path;

pub fn load(tx: &Tx, usage: usage::Book, home: &Path) -> Result<Components> {
    Ok(Components {
        agents: agents::load(tx)?,
        connectors: connectors::load(tx)?,
        skills: skills::load(tx, home)?,
        usage,
    })
}

pub fn show(view: &mut View) {
    let Components {
        agents: _,
        connectors: _,
        skills: _,
        usage: _,
    } = view.parts();
    agents::show(view);
    connectors::show(view);
    skills::show(view);
}
