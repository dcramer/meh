use libc::{_CS_DARWIN_USER_CACHE_DIR, _CS_DARWIN_USER_TEMP_DIR, c_int, confstr};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs, io,
    os::unix::{ffi::OsStringExt, fs::symlink},
    path::{Path, PathBuf},
};

const XCODE_SELECT_LINK: &str = "/var/db/xcode_select_link";
const DEFAULT_DEVELOPER_DIRS: [&str; 2] = [
    "/Applications/Xcode.app/Contents/Developer",
    "/Library/Developer/CommandLineTools",
];

pub const XCRUN_DB_NAME: &str = "xcrun_db";

#[derive(Serialize, Deserialize)]
pub struct UserFolders {
    pub temporary: PathBuf,
    pub cache: PathBuf,
}

pub struct MacosPaths {
    pub developer_dir: Option<PathBuf>,
    pub xcode_app: Option<PathBuf>,
    pub user_folders: Option<UserFolders>,
}

fn darwin_confstr_path(name: c_int) -> Option<PathBuf> {
    let mut buf = vec![0_u8; 1024];
    let len = unsafe { confstr(name, buf.as_mut_ptr().cast(), buf.len()) };
    buf.truncate(len.checked_sub(1).filter(|len| *len < buf.len())?);
    PathBuf::from(OsString::from_vec(buf)).canonicalize().ok()
}

fn existing_subdirs(base: &Path, subdirs: &[&str]) -> Vec<PathBuf> {
    let dirs = subdirs.iter().map(|name| base.join(name));
    dirs.filter(|path| path.exists()).collect()
}

impl MacosPaths {
    pub fn detect() -> Self {
        let selected = fs::read_link(XCODE_SELECT_LINK).ok();
        let defaults = DEFAULT_DEVELOPER_DIRS.map(PathBuf::from);
        let developer_dir = selected
            .into_iter()
            .chain(defaults)
            .find(|path| path.is_dir());
        let is_app = |path: &&Path| path.extension().is_some_and(|ext| ext == "app");
        let xcode_app = developer_dir
            .as_deref()
            .and_then(|dir| dir.ancestors().find(is_app));
        let user_folders = darwin_confstr_path(_CS_DARWIN_USER_TEMP_DIR)
            .zip(darwin_confstr_path(_CS_DARWIN_USER_CACHE_DIR));
        Self {
            xcode_app: xcode_app.map(Path::to_owned),
            developer_dir,
            user_folders: user_folders.map(|(temporary, cache)| UserFolders { temporary, cache }),
        }
    }

    pub fn toolchain_bin_dirs(&self) -> Vec<PathBuf> {
        const SUBDIRS: [&str; 2] = ["Toolchains/XcodeDefault.xctoolchain/usr/bin", "usr/bin"];
        self.developer_dir
            .as_ref()
            .map_or_else(Vec::new, |dir| existing_subdirs(dir, &SUBDIRS))
    }

    pub fn sdk_dir(&self) -> Option<PathBuf> {
        const SUBDIRS: [&str; 2] = [
            "Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk",
            "SDKs/MacOSX.sdk",
        ];
        existing_subdirs(self.developer_dir.as_ref()?, &SUBDIRS)
            .into_iter()
            .next()
    }
}

impl UserFolders {
    pub fn create_symlinks(
        &self,
        name: &str,
        temporary: &Path,
        cache: &Path,
    ) -> io::Result<Vec<PathBuf>> {
        let pairs = [(&self.temporary, temporary), (&self.cache, cache)];
        let mut links = vec![];
        for (folder, target) in pairs {
            fs::create_dir_all(target)?;
            let link = folder.join(name);
            symlink(target, &link)?;
            links.push(link);
        }
        Ok(links)
    }

    pub fn remove_files_with_prefix(&self, name: &str) {
        for folder in [&self.temporary, &self.cache] {
            let entries = fs::read_dir(folder).into_iter().flatten().flatten();
            let matching = entries.filter(|entry| {
                let file_name = entry.file_name();
                file_name.to_str().is_some_and(|s| s.starts_with(name))
            });
            for entry in matching {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}
