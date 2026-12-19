use crate::gateway::{
    Components, Result, View,
    base::Tx,
    components::{agents, connectors},
};

pub fn load(tx: &Tx) -> Result<Components> {
    Ok(Components {
        agents: agents::load(tx)?,
        connectors: connectors::load(tx)?,
    })
}

pub fn show(view: &mut View) {
    let Components {
        agents: _,
        connectors: _,
    } = view.parts();
    agents::show(view);
    connectors::show(view);
}
