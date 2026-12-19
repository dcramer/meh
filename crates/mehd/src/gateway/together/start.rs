use crate::gateway::{
    Components, Result, View,
    base::Tx,
    components::{agents, connectors, usage},
};

pub fn load(tx: &Tx, usage: usage::Book) -> Result<Components> {
    Ok(Components {
        agents: agents::load(tx)?,
        connectors: connectors::load(tx)?,
        usage,
    })
}

pub fn show(view: &mut View) {
    let Components {
        agents: _,
        connectors: _,
        usage: _,
    } = view.parts();
    agents::show(view);
    connectors::show(view);
}
