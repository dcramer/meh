pub fn name() -> Option<String> {
    let name = std::env::var("MEH_PRETEND").ok()?;
    (cfg!(debug_assertions) && !name.is_empty()).then_some(name)
}
