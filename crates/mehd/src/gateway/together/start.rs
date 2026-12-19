use crate::gateway::{Components, Result, View, base::Tx, components::agents};

pub fn load(tx: &Tx) -> Result<Components> {
    Ok(Components {
        agents: agents::load(tx)?,
    })
}

pub fn show(view: &mut View) {
    let Components { agents: _ } = view.parts();
    agents::show(view);
}
