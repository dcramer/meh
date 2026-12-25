use std::{
    fs, io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

pub use meh_link::keys::remove;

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

pub fn remove_or_report(file: &Path) {
    if let Err(error) = remove(file) {
        meh_telemetry::report!(error, "file.path" = %file.display(), "couldn't remove a file");
    }
}

pub fn beside(database: &Path) -> impl Iterator<Item = PathBuf> {
    BESIDE.into_iter().map(|more| {
        let mut path = database.to_owned().into_os_string();
        path.push(more);
        path.into()
    })
}

pub fn keep_to_you(database: &Path) -> io::Result<()> {
    match make(database) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    for file in beside(database).chain([database.to_owned()]) {
        let known = match fs::metadata(&file) {
            Ok(known) => known.permissions(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if known.mode() & 0o777 != ONLY_YOU {
            fs::set_permissions(&file, fs::Permissions::from_mode(ONLY_YOU))?;
        }
    }
    Ok(())
}

pub fn write_atomically(file: &Path, content: &[u8], mode: u32) -> io::Result<()> {
    let coming = file.with_file_name(format!("{:x}.coming", rand::random::<u64>()));
    let written = fs::write(&coming, content)
        .and_then(|()| fs::set_permissions(&coming, fs::Permissions::from_mode(mode)))
        .and_then(|()| fs::rename(&coming, file));
    if written.is_err() {
        let _ = fs::remove_file(&coming);
    }
    written
}

pub fn bring_to_disk(file: &Path) -> io::Result<()> {
    fs::File::options().write(true).open(file)?.sync_all()
}

pub fn bring_all_to_disk(folder: &Path) -> io::Result<()> {
    for its in fs::read_dir(folder)? {
        let its = its?;
        let kind = its.file_type()?;
        if kind.is_dir() {
            bring_all_to_disk(&its.path())?;
        } else if kind.is_file() {
            rustix::fs::fsync(fs::File::open(its.path())?)?;
        }
    }
    Ok(rustix::fs::fsync(fs::File::open(folder)?)?)
}

pub fn remove_if_there(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub fn replaces(coming: &Path, there: &Path) -> io::Result<()> {
    remove_if_there(there)?;
    fs::rename(coming, there)?;
    bring_folder_to_disk(there)
}

pub fn bring_folder_to_disk(file: &Path) -> io::Result<()> {
    let folder = file
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty());
    fs::File::open(folder.unwrap_or(Path::new(".")))?.sync_all()
}
