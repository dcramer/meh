use std::{
    fs, io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const ONLY_YOU: u32 = 0o600;
const BESIDE: [&str; 3] = ["-wal", "-shm", "-journal"];

pub fn make_empty(file: &Path) -> io::Result<()> {
    remove(file)?;
    make(file)
}

fn make(file: &Path) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true).mode(ONLY_YOU);
    options.open(file).map(drop)
}

pub fn remove(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub fn beside(database: &Path) -> impl Iterator<Item = PathBuf> {
    BESIDE.into_iter().map(|more| {
        let mut path = database.to_owned().into_os_string();
        path.push(more);
        path.into()
    })
}

pub fn bring_to_disk(file: &Path) -> io::Result<()> {
    fs::File::options().write(true).open(file)?.sync_all()
}

pub fn bring_folder_to_disk(file: &Path) -> io::Result<()> {
    let folder = file
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    fs::File::open(folder.unwrap_or(Path::new(".")))?.sync_all()
}
