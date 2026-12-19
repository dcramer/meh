use crate::gateway::{
    Components, Result, View,
    base::Tx,
    components::{agents, connectors, connectors::icons::Web, skills, usage},
};
use std::path::Path;

pub fn load(tx: &Tx, usage: usage::Book, home: &Path, icons: Web) -> Result<Components> {
    Ok(Components {
        agents: agents::load(tx)?,
        connectors: connectors::load(tx, icons)?,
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
