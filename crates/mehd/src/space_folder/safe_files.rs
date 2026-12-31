use super::{Result, SpaceFolderError};
use meh_daemon_common::files::ONLY_YOU;
use meh_link::api::spaces::SpaceEntry;
use rustix::{
    fd::OwnedFd,
    fs::{
        AtFlags, Dir, FileType, Mode, OFlags, RawMode, Stat, chmodat, fchmod, fsync, mkdirat, open,
        openat, renameat, statat, unlinkat,
    },
    io::Errno,
    path::Arg,
};
use sha2::{Digest as _, Sha256};
use std::{
    fs::File,
    io::{self, Read as _, Write as _},
    os::unix::fs::MetadataExt as _,
    path::Path,
};

const MAX_ENTRIES: usize = 5000;
const CHUNK_BYTES: usize = 64 * 1024;
const FOLDER_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const READ_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);
const CREATE_FLAGS: OFlags = OFlags::WRONLY
    .union(OFlags::CREATE)
    .union(OFlags::EXCL)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

pub struct Folder(OwnedFd);

pub struct Read {
    pub bytes: Vec<u8>,
    pub hash: String,
    pub is_cut_off: bool,
}

impl Read {
    pub fn empty() -> Self {
        Self {
            bytes: vec![],
            hash: meh_link::icons::sum_of(b""),
            is_cut_off: false,
        }
    }

    pub fn text(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.bytes).into_owned();
        if self.is_cut_off {
            while text.ends_with(char::REPLACEMENT_CHARACTER) {
                text.pop();
            }
        }
        text
    }
}

fn unfinished_name() -> String {
    format!(".{:016x}.new", rand::random::<u64>())
}

pub fn is_unfinished(name: &str) -> bool {
    let random = name
        .strip_prefix('.')
        .and_then(|its| its.strip_suffix(".new"));
    random.is_some_and(|its| its.len() == 16 && its.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn mode(bits: u32) -> Mode {
    Mode::from_raw_mode(bits as RawMode)
}

fn type_of(stat: &Stat) -> FileType {
    FileType::from_raw_mode(stat.st_mode)
}

fn refused(name: &str, error: Errno) -> SpaceFolderError {
    match error {
        Errno::NOENT => SpaceFolderError::NoFile,
        Errno::LOOP | Errno::NOTDIR | Errno::MLINK | Errno::NXIO => {
            SpaceFolderError::Unsafe(name.to_owned())
        }
        error => SpaceFolderError::Io(error.into()),
    }
}

impl Folder {
    pub fn open(path: &Path) -> Result<Option<Self>> {
        match open(path, FOLDER_FLAGS, Mode::empty()) {
            Ok(folder) => Ok(Some(Self(folder))),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(refused(&path.display().to_string(), error)),
        }
    }

    pub fn folder(&self, name: &str) -> Result<Self> {
        let found = openat(&self.0, name, FOLDER_FLAGS, Mode::empty());
        found.map(Self).map_err(|error| refused(name, error))
    }

    pub fn make_folder(&self, name: &str) -> Result<Self> {
        match mkdirat(&self.0, name, mode(ONLY_YOU)) {
            Ok(()) | Err(Errno::EXIST) => self.folder(name),
            Err(error) => Err(refused(name, error)),
        }
    }

    fn stat(&self, name: &str) -> Result<Option<Stat>> {
        match statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(Some(stat)),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(refused(name, error)),
        }
    }

    pub fn has(&self, name: &str) -> Result<bool> {
        Ok(self.stat(name)?.is_some())
    }

    pub fn is_folder(&self, name: &str) -> Result<bool> {
        let stat = self.stat(name)?.ok_or(SpaceFolderError::NoFile)?;
        Ok(type_of(&stat) == FileType::Directory)
    }

    pub fn bytes_of(&self, name: &str) -> Result<u64> {
        let stat = self.stat(name)?.ok_or(SpaceFolderError::NoFile)?;
        Ok(stat.st_size as u64)
    }

    fn open_file(&self, name: &str) -> Result<File> {
        let found = openat(&self.0, name, READ_FLAGS, Mode::empty());
        let file = File::from(found.map_err(|error| refused(name, error))?);
        match file.metadata()?.is_file() {
            true => Ok(file),
            false => Err(SpaceFolderError::Unsafe(name.to_owned())),
        }
    }

    fn open_file_strict(&self, name: &str) -> Result<File> {
        let file = self.open_file(name)?;
        if file.metadata()?.nlink() > 1 {
            return Err(SpaceFolderError::Unsafe(name.to_owned()));
        }
        Ok(file)
    }

    pub fn read(&self, name: &str, most: usize) -> Result<Read> {
        let file = self.open_file(name)?;
        read_bounded_file(file, most)
    }

    pub fn read_strict_capped(&self, name: &str, most: usize) -> Result<Option<Vec<u8>>> {
        let mut file = self.open_file_strict(name)?;
        if file.metadata()?.len() > most as u64 {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        let mut chunk = vec![0; CHUNK_BYTES];
        loop {
            let read = match file.read(&mut chunk) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                read => read?,
            };
            if read == 0 {
                break;
            }
            if bytes.len().saturating_add(read) > most {
                return Ok(None);
            }
            bytes.extend_from_slice(&chunk[..read]);
        }
        Ok(Some(bytes))
    }

    pub fn list_raw(&self) -> Result<Vec<(String, FileType)>> {
        let mut names = vec![];
        for entry in Dir::read_from(&self.0).map_err(io::Error::from)? {
            let entry = entry.map_err(io::Error::from)?;
            let name = entry
                .file_name()
                .to_str()
                .map(str::to_owned)
                .map_err(|_| SpaceFolderError::Unsafe("non-UTF-8 file name".to_owned()))?;
            if !matches!(&*name, "." | "..") {
                names.push(name);
            }
        }
        names.sort();
        let mut out = Vec::with_capacity(names.len().min(MAX_ENTRIES));
        for name in names {
            let Some(stat) = self.stat(&name)? else {
                continue;
            };
            out.push((name, type_of(&stat)));
            if out.len() == MAX_ENTRIES {
                break;
            }
        }
        Ok(out)
    }

    pub fn is_exactly(&self, name: &str, bytes: &[u8], bits: u32) -> Result<bool> {
        let Some(stat) = self.stat(name)? else {
            return Ok(false);
        };
        let is_as_set = type_of(&stat) == FileType::RegularFile
            && Mode::from_raw_mode(stat.st_mode) == mode(bits)
            && stat.st_size as usize == bytes.len();
        Ok(is_as_set && self.read(name, bytes.len())?.bytes == bytes)
    }

    pub fn create_if_missing(&self, name: &str, bits: u32) -> Result<()> {
        match openat(&self.0, name, CREATE_FLAGS, mode(bits)) {
            Ok(_) | Err(Errno::EXIST) => Ok(()),
            Err(error) => Err(refused(name, error)),
        }
    }

    pub fn move_folder(&self, name: &str, to: &Self, new_name: &str) -> Result<()> {
        self.folder(name)?;
        renameat(&self.0, name, &to.0, new_name).map_err(|error| refused(name, error))?;
        fsync(&to.0).map_err(io::Error::from)?;
        Ok(fsync(&self.0).map_err(io::Error::from)?)
    }

    pub fn replace_file(&self, name: &str, bytes: &[u8], bits: u32) -> Result<()> {
        let stat = self.stat(name)?;
        if stat.is_some_and(|stat| type_of(&stat) != FileType::RegularFile) {
            return Err(SpaceFolderError::Unsafe(name.to_owned()));
        }
        self.replace(name, bytes, bits)
    }

    pub fn replace(&self, name: &str, bytes: &[u8], bits: u32) -> Result<()> {
        let new_name = unfinished_name();
        let written = self.write_new(&new_name, bytes, bits);
        let replaced = written.and_then(|()| {
            let renamed = renameat(&self.0, &new_name, &self.0, name);
            renamed.map_err(|error| refused(name, error))
        });
        if replaced.is_err() {
            let _ = unlinkat(&self.0, &new_name, AtFlags::empty());
            return replaced;
        }
        Ok(fsync(&self.0).map_err(io::Error::from)?)
    }

    fn write_new(&self, name: &str, bytes: &[u8], bits: u32) -> Result<()> {
        let new = openat(&self.0, name, CREATE_FLAGS, mode(0o600));
        let mut file = File::from(new.map_err(|error| refused(name, error))?);
        file.write_all(bytes)?;
        fchmod(&file, mode(bits)).map_err(io::Error::from)?;
        Ok(file.sync_all()?)
    }

    pub fn list(&self) -> Result<Vec<SpaceEntry>> {
        let mut names = vec![];
        for entry in Dir::read_from(&self.0).map_err(io::Error::from)? {
            let entry = entry.map_err(io::Error::from)?;
            let name = entry.file_name().to_str().map(str::to_owned);
            names.extend(name.ok().filter(|name| !matches!(&**name, "." | "..")));
        }
        names.sort();
        let mut entries = vec![];
        for name in names {
            let Some(stat) = self.stat(&name)? else {
                continue;
            };
            let is_folder = match type_of(&stat) {
                FileType::Directory => true,
                FileType::RegularFile => false,
                _ => continue,
            };
            entries.push(SpaceEntry {
                name,
                is_folder,
                bytes: if is_folder { 0 } else { stat.st_size as u64 },
                changed_ms: u64::try_from(stat.st_mtime).unwrap_or_default() * 1000,
            });
            if entries.len() == MAX_ENTRIES {
                break;
            }
        }
        Ok(entries)
    }

    pub fn remove(&self, name: impl Arg + Copy) -> io::Result<()> {
        match unlinkat(&self.0, name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => return Ok(()),
            Err(Errno::ISDIR | Errno::PERM) => {}
            Err(error) => return Err(error.into()),
        }
        let folder = match openat(&self.0, name, FOLDER_FLAGS, Mode::empty()) {
            Err(Errno::ACCESS) => {
                chmodat(&self.0, name, mode(ONLY_YOU), AtFlags::empty())?;
                openat(&self.0, name, FOLDER_FLAGS, Mode::empty())?
            }
            folder => folder?,
        };
        fchmod(&folder, mode(ONLY_YOU))?;
        Self(folder).remove_all()?;
        match unlinkat(&self.0, name, AtFlags::REMOVEDIR) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn remove_all(&self) -> io::Result<()> {
        for entry in Dir::read_from(&self.0)? {
            let entry = entry?;
            let name = entry.file_name();
            if !matches!(name.to_bytes(), b"." | b"..") {
                self.remove(name)?;
            }
        }
        Ok(())
    }
}

fn read_bounded_file(mut file: File, most: usize) -> Result<Read> {
    let (mut bytes, mut hash) = (vec![], Sha256::new());
    let mut chunk = vec![0; CHUNK_BYTES];
    let mut is_cut_off = false;
    loop {
        let read = match file.read(&mut chunk) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            read => read?,
        };
        if read == 0 {
            break;
        }
        hash.update(&chunk[..read]);
        let kept = read.min(most - bytes.len());
        bytes.extend_from_slice(&chunk[..kept]);
        is_cut_off |= kept < read;
    }
    Ok(Read {
        bytes,
        hash: meh_link::build::hex(hash),
        is_cut_off,
    })
}
