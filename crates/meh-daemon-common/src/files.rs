use meh_link::{
    api::Hidden,
    keys::{replace_private, write_private},
};
use meh_proto::{
    content::{Block, Data},
    id::{ParcelId, ThreadId},
};
use std::{
    collections::{BTreeSet, HashSet},
    fs::{DirBuilder, remove_dir_all},
    io,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, UNIX_EPOCH},
};
use url::Url;

const SECRETS: &str = "secrets";
const RESOURCES: &str = "resources";
static SECRETS_CHANGE: Mutex<()> = Mutex::new(());
pub const ONLY_YOU: u32 = 0o700;

#[derive(Clone, Debug)]
pub struct Files(PathBuf);

pub struct Coming(PathBuf);

impl Coming {
    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn becomes(self, folder: &Path) -> io::Result<()> {
        make(folder.parent().unwrap_or(folder))?;
        match std::fs::rename(&self.0, folder) {
            Err(_) if folder.is_dir() => Ok(()),
            done => done,
        }
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        let _ = remove_dir_all(&self.0);
    }
}

#[derive(Default)]
pub struct Names(HashSet<String>);

impl Names {
    pub fn pick(&mut self, wanted: &str) -> String {
        let last = Path::new(wanted).file_name();
        let last = last.map_or("file".into(), |last| last.to_string_lossy());
        let again = (2..).map(|count| format!("{count}-{last}"));
        let mut all = std::iter::once(last.clone().into_owned()).chain(again);
        let free = all.find(|name| self.0.insert(name.to_lowercase()));
        free.unwrap_or_default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CanSee {
    Everything,
    OnlyItsOwn,
}

impl CanSee {
    pub fn of_one(is_sandboxed: bool) -> Self {
        match is_sandboxed {
            true => Self::OnlyItsOwn,
            false => Self::Everything,
        }
    }
}

fn one_of_many(kind: &str) -> String {
    format!("{kind}-{:x}", rand::random::<u64>())
}

fn make(folder: &Path) -> io::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(ONLY_YOU)
        .create(folder)
}

fn no_other_secret_changes() -> MutexGuard<'static, ()> {
    let turn = SECRETS_CHANGE.lock();
    turn.unwrap_or_else(PoisonError::into_inner)
}

fn delete_old_ones(secrets: &Path, now_ms: u64) -> io::Result<()> {
    let all = match std::fs::read_dir(secrets) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        all => all?,
    };
    let now = UNIX_EPOCH + Duration::from_millis(now_ms);
    let mut stay = 0;
    for one in all {
        let one = one?;
        match one.metadata()?.modified()? <= now {
            true => std::fs::remove_file(one.path())?,
            false => stay += 1,
        }
    }
    match stay {
        0 => std::fs::remove_dir(secrets),
        _ => Ok(()),
    }
}

impl Files {
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    pub fn folder(&self) -> &Path {
        &self.0
    }

    pub fn threads(&self) -> io::Result<BTreeSet<ThreadId>> {
        let all = match std::fs::read_dir(&self.0) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
            all => all?,
        };
        let names = all.map(|one| Ok(one?.file_name().to_string_lossy().parse().ok()));
        names.filter_map(io::Result::transpose).collect()
    }

    pub fn root(&self) -> &Path {
        &self.0
    }

    pub fn of(&self, thread: ThreadId) -> PathBuf {
        self.0.join(thread.to_string())
    }

    pub fn of_parcel(&self, thread: ThreadId, parcel: ParcelId) -> PathBuf {
        self.of(thread).join(parcel.to_string())
    }

    pub fn resources(&self, thread: ThreadId) -> PathBuf {
        self.of(thread).join(RESOURCES)
    }

    pub fn resource_dir(&self, thread: ThreadId, seq: u64, index: usize) -> PathBuf {
        self.resources(thread).join(format!("{seq}-{index}"))
    }

    pub fn find_resource(
        &self,
        thread: ThreadId,
        seq: u64,
        index: usize,
    ) -> Option<(PathBuf, Option<String>)> {
        let dir = self.resource_dir(thread, seq, index);
        let entries = std::fs::read_dir(&dir).ok()?;
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_file() {
                continue;
            }
            let name = entry.file_name();
            if name.to_str().is_some_and(|name| name.starts_with('.')) {
                continue;
            }
            let mime = std::fs::read_to_string(dir.join(".mime"))
                .ok()
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty());
            return Some((entry.path(), mime));
        }
        None
    }

    pub fn save_resource(
        &self,
        thread: ThreadId,
        seq: u64,
        index: usize,
        name: &str,
        bytes: &[u8],
        mime: &str,
    ) -> io::Result<PathBuf> {
        let dir = self.resource_dir(thread, seq, index);
        make(&dir)?;
        let mime_path = dir.join(".mime");
        let _ = std::fs::remove_file(&mime_path);
        write_private(&mime_path, mime.as_bytes())?;
        let path = dir.join(name);
        let temp = dir.join(format!(".tmp-{name}"));
        let _ = std::fs::remove_file(&temp);
        let saved = write_private(&temp, bytes).and_then(|()| std::fs::rename(&temp, &path));
        if saved.is_err() {
            let _ = std::fs::remove_file(&temp);
            let _ = std::fs::remove_file(&mime_path);
        }
        saved?;
        Ok(path)
    }

    pub fn secrets(&self, thread: ThreadId) -> PathBuf {
        self.of(thread).join(SECRETS)
    }

    pub fn secret(&self, thread: ThreadId, name: &str) -> PathBuf {
        self.secrets(thread).join(name)
    }

    pub fn save_secret(
        &self,
        thread: ThreadId,
        name: &str,
        value: &Hidden,
        until_ms: u64,
    ) -> io::Result<PathBuf> {
        let _alone = no_other_secret_changes();
        make(&self.secrets(thread))?;
        let path = self.secret(thread, name);
        replace_private(&path, value.0.as_bytes())?;
        let is_there_until = UNIX_EPOCH + Duration::from_millis(until_ms);
        std::fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(is_there_until)?;
        Ok(path)
    }

    pub fn has_secret(&self, thread: ThreadId, name: &str, value: &Hidden) -> bool {
        std::fs::read(self.secret(thread, name)).is_ok_and(|kept| kept == value.0.as_bytes())
    }

    pub fn forget_old_secrets(&self, now_ms: u64) -> io::Result<()> {
        let _alone = no_other_secret_changes();
        let each = self.threads()?.into_iter();
        let each = each.map(|thread| delete_old_ones(&self.secrets(thread), now_ms));
        let all: Vec<_> = each.collect();
        all.into_iter().collect()
    }

    pub fn forget_secret(&self, thread: ThreadId, name: &str) -> io::Result<()> {
        let _alone = no_other_secret_changes();
        std::fs::remove_file(self.secret(thread, name))
    }

    pub fn forget_secrets(&self, thread: ThreadId) -> io::Result<()> {
        let _alone = no_other_secret_changes();
        crate::private::remove_if_there(&self.secrets(thread))
    }

    pub fn holds_a_secret_at(&self, path: &Path) -> bool {
        path_touches_secrets(&self.0, path)
            || path
                .canonicalize()
                .is_ok_and(|real| path_touches_secrets(&self.0, &real))
    }

    pub fn keep(&self, thread: ThreadId, name: &str, from: &Path) -> io::Result<PathBuf> {
        let folder = self.of(thread).join(one_of_many("from-it"));
        make(&folder)?;
        let path = folder.join(name);
        std::fs::rename(from, &path)?;
        Ok(path)
    }

    pub fn share(
        &self,
        thread: ThreadId,
        with: &str,
        path: &Path,
        can_see: CanSee,
    ) -> io::Result<PathBuf> {
        let name = path.file_name().unwrap_or_default();
        if !self.0.canonicalize().is_ok_and(|all| path.starts_with(all)) {
            if can_see == CanSee::Everything {
                return Ok(path.to_owned());
            }
            let folder = self.of(thread).join(with).join(one_of_many("copy"));
            make(&folder)?;
            let own = folder.join(name);
            std::fs::copy(path, &own)?;
            return Ok(own);
        }
        let from = path.parent().and_then(Path::file_name).unwrap_or_default();
        let folder = self.of(thread).join(with).join(from);
        let own = folder.join(name);
        make(&folder)?;
        if can_see == CanSee::OnlyItsOwn {
            std::fs::copy(path, &own)?;
            return Ok(own);
        }
        match std::fs::hard_link(path, &own) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
            _ => Ok(own),
        }
    }

    pub fn forget_parcel(&self, thread: ThreadId, parcel: ParcelId) {
        let _ = remove_dir_all(self.of_parcel(thread, parcel));
    }

    pub fn coming(&self) -> io::Result<Coming> {
        let folder = self.0.join(one_of_many("coming"));
        make(&folder)?;
        Ok(Coming(folder))
    }

    pub fn save_what_no_agent_takes(
        &self,
        thread: ThreadId,
        message: &str,
        content: &mut [Block],
    ) -> io::Result<()> {
        let mut names = Names::default();
        let folder = self.of(thread).join(message);
        for block in content {
            let Block::Resource {
                uri,
                data: Data::Base64(data),
                ..
            } = block
            else {
                continue;
            };
            let bytes = decoded(data)?;
            let path = folder.join(names.pick(uri));
            make(&folder)?;
            std::fs::write(&path, bytes)?;
            *block = link(&path)?;
        }
        Ok(())
    }
}

fn decoded(data: &str) -> io::Result<Vec<u8>> {
    use base64::prelude::*;
    BASE64_STANDARD.decode(data).map_err(io::Error::other)
}

pub fn link(path: &Path) -> io::Result<Block> {
    let uri = Url::from_file_path(path);
    let uri = uri.map_err(|()| io::Error::other("that isn't a whole path"))?;
    let name = path.file_name().unwrap_or_default();
    Ok(Block::ResourceLink {
        uri: uri.into(),
        name: name.to_string_lossy().into_owned(),
        mime: None,
        bytes: Some(path.metadata()?.len()),
        resource: None,
    })
}

fn path_of(block: &Block) -> Option<PathBuf> {
    let Block::ResourceLink { uri, .. } = block else {
        return None;
    };
    let uri = Url::parse(uri).ok()?;
    uri.to_file_path().ok()
}

pub fn path_is_under(path: &Path, root: &Path) -> bool {
    let real_root = root.canonicalize().ok();
    let real_path = path.canonicalize().ok();
    let check = |p: &Path, r: &Path| lexical_is_under(p, &[r]);
    check(path, root)
        || real_root.as_deref().is_some_and(|r| check(path, r))
        || real_path.as_deref().is_some_and(|p| check(p, root))
        || real_path
            .as_deref()
            .zip(real_root.as_deref())
            .is_some_and(|(p, r)| check(p, r))
}

pub fn lexical_is_under<P: AsRef<Path>>(path: &Path, roots: &[P]) -> bool {
    fn strip(x: &Path) -> &Path {
        x.strip_prefix("/System/Volumes/Data").unwrap_or(x)
    }
    if cfg!(target_os = "macos") {
        let p = strip(path).to_string_lossy().to_lowercase();
        roots.iter().any(|root| {
            let r = strip(root.as_ref()).to_string_lossy().to_lowercase();
            p == r || p.starts_with(&format!("{r}/"))
        })
    } else {
        roots.iter().any(|root| path.starts_with(root.as_ref()))
    }
}

pub fn path_touches_secrets(files_root: &Path, path: &Path) -> bool {
    let real_root = files_root.canonicalize().ok();
    let roots = std::iter::once(files_root).chain(real_root.as_deref());
    let mut roots = roots;
    roots.any(|root| touches_secrets(root, path))
}

fn normalized_components(path: &Path) -> Vec<String> {
    let path = if cfg!(target_os = "macos") {
        path.strip_prefix("/System/Volumes/Data").unwrap_or(path)
    } else {
        path
    };
    let mut parts = vec![];
    for part in path.components() {
        match part {
            std::path::Component::Normal(name) => {
                let name = name.to_string_lossy();
                parts.push(match cfg!(target_os = "macos") {
                    true => name.to_lowercase(),
                    false => name.into_owned(),
                });
            }
            std::path::Component::ParentDir => {
                parts.pop();
            }
            std::path::Component::RootDir
            | std::path::Component::CurDir
            | std::path::Component::Prefix(_) => {}
        }
    }
    parts
}

fn touches_secrets(files_root: &Path, path: &Path) -> bool {
    if !path.is_absolute() || !files_root.is_absolute() {
        return false;
    }
    let root = normalized_components(files_root);
    let candidate = normalized_components(path);
    if root.starts_with(candidate.as_slice()) {
        return true;
    }
    let Some(within) = candidate.strip_prefix(root.as_slice()) else {
        return false;
    };
    match within {
        [] | [_] => true,
        [_, kind, ..] => kind == SECRETS,
    }
}

pub fn as_paths(content: Vec<Block>) -> Vec<Block> {
    let mut paths = String::new();
    let mut rest = vec![];
    for block in content {
        match path_of(&block) {
            Some(path) => paths.push_str(&format!("\n{}", path.display())),
            None => rest.push(block),
        }
    }
    let files = (!paths.is_empty()).then(|| {
        format!("Files that came with this message. Copy one before you change it:{paths}")
    });
    files.map(Block::text).into_iter().chain(rest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::content::Looks;

    #[test]
    fn a_sandbox_gets_a_copy_of_what_it_couldnt_see() {
        let folder = meh_testing::TestDir::new();
        let files = Files::new(folder.join("files"));
        make(&files.0).unwrap();
        let thread = ThreadId::made_at(1);
        let path = folder.canonicalize().unwrap().join("notes");
        std::fs::write(&path, "mine").unwrap();
        let open = files.share(thread, "m", &path, CanSee::Everything);
        assert_eq!(open.unwrap(), path);
        let own = files.share(thread, "m", &path, CanSee::OnlyItsOwn).unwrap();
        assert!(own.starts_with(files.of(thread)) && own.ends_with("notes"));
        std::fs::write(&own, "changed").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    }
    use base64::prelude::*;

    #[test]
    fn a_name_is_never_a_path_and_never_used_twice() {
        let mut names = Names::default();
        let all = ["app.zip", "../../etc/app.zip", "/a/APP.zip", "..", ""];
        let picked = all.map(|name| names.pick(name));
        let expected = ["app.zip", "2-app.zip", "3-APP.zip", "file", "2-file"];
        assert_eq!(picked, expected);
    }

    #[test]
    fn what_no_agent_takes_is_saved_and_given_as_a_path() {
        let folder = meh_testing::TestDir::new();
        let files = Files::new(folder.join("my files"));
        let thread = ThreadId::made_at(1);
        let attached = |name: &str, data| Block::Resource {
            uri: format!("file:///{name}"),
            mime: "application/octet-stream".into(),
            data,
            looks: Looks::default(),
            card: None,
        };
        let bytes = b"%PDF\xff";
        let pdf = attached("100% done.pdf", Data::Base64(BASE64_STANDARD.encode(bytes)));
        let notes = attached("notes.md", Data::Text("# Notes".into()));
        let mut content = vec![pdf, notes.clone(), Block::text("Read these")];
        for _ in 0..2 {
            let mut again = content.clone();
            files
                .save_what_no_agent_takes(thread, "one", &mut again)
                .unwrap();
            let path = files.of(thread).join("one/100% done.pdf");
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            let said = format!(
                "Files that came with this message. Copy one before you change it:\n{}",
                path.display()
            );
            let expected = [Block::text(said), notes.clone(), Block::text("Read these")];
            assert_eq!(as_paths(again), expected);
        }
        content.remove(0);
        assert_eq!(as_paths(content.clone()), content, "nothing else changes");
    }

    #[test]
    fn a_web_page_stays_a_link() {
        let page = vec![Block::ResourceLink {
            uri: "https://example.com/".into(),
            name: "Example".into(),
            mime: None,
            bytes: None,
            resource: None,
        }];
        assert_eq!(as_paths(page.clone()), page);
    }

    #[test]
    fn what_didnt_come_whole_leaves_nothing() {
        let folder = meh_testing::TestDir::new();
        let files = Files::new(folder.join("files"));
        let (thread, parcel) = (ThreadId::made_at(1), ParcelId::made_at(1));
        let there = files.of_parcel(thread, parcel);

        let coming = files.coming().unwrap();
        std::fs::write(coming.path().join("a"), "half").unwrap();
        drop(coming);
        assert_eq!(std::fs::read_dir(files.folder()).unwrap().count(), 0);

        for text in ["first", "second"] {
            let coming = files.coming().unwrap();
            std::fs::write(coming.path().join("a"), text).unwrap();
            coming.becomes(&there).unwrap();
        }
        assert_eq!(std::fs::read(there.join("a")).unwrap(), b"first");
        assert_eq!(std::fs::read_dir(files.folder()).unwrap().count(), 1);
    }

    #[test]
    fn folders_that_contain_secrets_count_as_secrets() {
        let folder = meh_testing::TestDir::new();
        let files = Files::new(folder.join("files"));
        let thread = ThreadId::made_at(1);
        make(&files.secrets(thread)).unwrap();
        let key = files.secret(thread, "KEY");
        std::fs::write(&key, "secret").unwrap();
        let parcel = files.of_parcel(thread, ParcelId::made_at(2)).join("a.bin");
        make(parcel.parent().unwrap()).unwrap();
        std::fs::write(&parcel, "ok").unwrap();

        for secret in [
            folder.to_path_buf(),
            files.root().to_path_buf(),
            files.of(thread),
            files.secrets(thread),
            key,
        ] {
            assert!(files.holds_a_secret_at(&secret), "{}", secret.display());
            assert!(
                path_touches_secrets(files.root(), &secret),
                "{}",
                secret.display()
            );
        }
        let worktree = folder.join("worktrees/proj/t1");
        let chat = folder.join("chats/t1");
        for safe in [&parcel, &worktree, &chat] {
            assert!(!files.holds_a_secret_at(safe), "{}", safe.display());
            assert!(
                !path_touches_secrets(files.root(), safe),
                "{}",
                safe.display()
            );
        }
    }
}
