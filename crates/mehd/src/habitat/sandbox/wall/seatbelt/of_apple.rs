use libc::{_CS_DARWIN_USER_CACHE_DIR, _CS_DARWIN_USER_TEMP_DIR, c_int, confstr};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs, io,
    os::unix::{ffi::OsStringExt, fs::symlink},
    path::{Path, PathBuf},
};

const CHOSEN: &str = "/var/db/xcode_select_link";
const USUAL: [&str; 2] = [
    "/Applications/Xcode.app/Contents/Developer",
    "/Library/Developer/CommandLineTools",
];

pub const TOOLS: &str = "xcrun_db";

#[derive(Serialize, Deserialize)]
pub struct UserFolders {
    pub temporary: PathBuf,
    pub cache: PathBuf,
}

pub struct Apple {
    pub developer: Option<PathBuf>,
    pub xcode: Option<PathBuf>,
    pub folders: Option<UserFolders>,
}

fn said_by_the_system(name: c_int) -> Option<PathBuf> {
    let mut said = vec![0_u8; 1024];
    let long = unsafe { confstr(name, said.as_mut_ptr().cast(), said.len()) };
    said.truncate(long.checked_sub(1).filter(|long| *long < said.len())?);
    PathBuf::from(OsString::from_vec(said)).canonicalize().ok()
}

fn there(base: &Path, all: &[&str]) -> Vec<PathBuf> {
    let all = all.iter().map(|name| base.join(name));
    all.filter(|path| path.exists()).collect()
}

impl Apple {
    pub fn here() -> Self {
        let chosen = fs::read_link(CHOSEN).ok();
        let usual = USUAL.map(PathBuf::from);
        let developer = chosen.into_iter().chain(usual).find(|path| path.is_dir());
        let is_app = |path: &&Path| path.extension().is_some_and(|it| it == "app");
        let xcode = developer
            .as_deref()
            .and_then(|its| its.ancestors().find(is_app));
        let folders = said_by_the_system(_CS_DARWIN_USER_TEMP_DIR)
            .zip(said_by_the_system(_CS_DARWIN_USER_CACHE_DIR));
        Self {
            xcode: xcode.map(Path::to_owned),
            developer,
            folders: folders.map(|(temporary, cache)| UserFolders { temporary, cache }),
        }
    }

    pub fn programs(&self) -> Vec<PathBuf> {
        const IN: [&str; 2] = ["Toolchains/XcodeDefault.xctoolchain/usr/bin", "usr/bin"];
        self.developer
            .as_ref()
            .map_or_else(Vec::new, |its| there(its, &IN))
    }

    pub fn headers(&self) -> Option<PathBuf> {
        const IN: [&str; 2] = [
            "Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk",
            "SDKs/MacOSX.sdk",
        ];
        there(self.developer.as_ref()?, &IN).into_iter().next()
    }
}

impl UserFolders {
    pub fn lead_into(
        &self,
        name: &str,
        temporary: &Path,
        cache: &Path,
    ) -> io::Result<Vec<PathBuf>> {
        let all = [(&self.temporary, temporary), (&self.cache, cache)];
        let mut links = vec![];
        for (folder, to) in all {
            fs::create_dir_all(to)?;
            let link = folder.join(name);
            symlink(to, &link)?;
            links.push(link);
        }
        Ok(links)
    }

    pub fn forget(&self, name: &str) {
        for folder in [&self.temporary, &self.cache] {
            let all = fs::read_dir(folder).into_iter().flatten().flatten();
            let its = all.filter(|entry| {
                let own = entry.file_name();
                own.to_str().is_some_and(|own| own.starts_with(name))
            });
            for link in its {
                let _ = fs::remove_file(link.path());
            }
        }
    }
}
