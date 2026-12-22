#[cfg(unix)]
pub mod host;
pub mod viewer;

fn is_answered(input: &meh_link::api::Input) -> bool {
    use meh_link::api::Input;
    matches!(input, Input::Copy { .. } | Input::Point { .. })
}
