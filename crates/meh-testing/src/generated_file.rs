#[track_caller]
pub fn generated_file_is_current(file: &str, content: &str) {
    if std::env::var_os("MEH_WRITE_TYPES").is_some() {
        std::fs::write(file, content).unwrap();
    }
    let has = std::fs::read_to_string(file).unwrap_or_default();
    assert!(
        has == content,
        "{} is out of date. mise types writes it",
        file.trim_start_matches("../")
    );
}
