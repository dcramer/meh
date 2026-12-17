use crate::load::Load;

pub fn load() -> Option<Load> {
    let load = std::env::var("MEH_PRETEND_LOAD").ok()?;
    let load = cfg!(debug_assertions).then(|| serde_json::from_str(&load))?;
    Some(load.expect("MEH_PRETEND_LOAD is a load"))
}

pub fn name() -> Option<String> {
    let name = std::env::var("MEH_PRETEND").ok()?;
    (cfg!(debug_assertions) && !name.is_empty()).then_some(name)
}
