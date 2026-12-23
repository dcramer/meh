use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

const COMING: &str = "coming-";
pub const NOBODY_FINISHES: Duration = Duration::from_secs(60 * 60);

pub struct Coming(PathBuf);

impl Coming {
    pub fn to(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let name = format!("{COMING}{:x}", rand::random::<u64>());
        Ok(Self(folder.join(name)))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn stays_as(self, sum: &str) -> io::Result<()> {
        fs::rename(&self.0, self.0.with_file_name(sum))
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn is_coming(name: &str) -> bool {
    name.starts_with(COMING)
}
