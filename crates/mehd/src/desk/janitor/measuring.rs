use crate::{desk::Desk, worker::WorkerError};
use meh_link::disk::Taken;
use meh_proto::id::ThreadId;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    os::unix::fs::MetadataExt as _,
    path::PathBuf,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Worktree,
    Files,
    MadeBy(String),
    KeptBy(String),
}

pub type Owners = HashMap<PathBuf, (ThreadId, Part)>;

impl Part {
    fn count(&self, taken: &mut Taken, bytes: u64) {
        match self {
            Self::Worktree => taken.worktree_bytes += bytes,
            Self::Files => taken.files_bytes += bytes,
            Self::MadeBy(id) => {
                taken.extensions.entry(id.clone()).or_default().goes_bytes += bytes;
            }
            Self::KeptBy(id) => {
                taken.extensions.entry(id.clone()).or_default().stays_bytes += bytes;
            }
        }
    }
}

impl Desk {
    pub(super) async fn measure_folders(&self) -> Result<(), WorkerError> {
        let files = self.home().files();
        let mut owners = Owners::new();
        for (thread, tree) in self.worker().look_up(|reads| reads.folders())? {
            owners.insert(tree, (thread, Part::Worktree));
            owners.insert(files.of(thread), (thread, Part::Files));
        }
        let find = self.finds_what_extensions_leave();
        let measuring = move || {
            owners.extend(find());
            sizes(&owners)
        };
        let each = meh_telemetry::blocking(measuring).await?;
        self.has_measured_folders(each);
        Ok(())
    }
}

fn sizes(owners: &Owners) -> BTreeMap<ThreadId, Taken> {
    const BLOCK: u64 = 512;
    let (mut each, mut linked) = (BTreeMap::<_, Taken>::new(), HashSet::new());
    let is_within_another = |path: &PathBuf| {
        let mut above = path.ancestors().skip(1);
        above.any(|above| owners.contains_key(above))
    };
    let roots = owners.iter().filter(|(path, _)| !is_within_another(path));
    let mut folders: Vec<_> = roots.map(|(path, owner)| (path.clone(), owner)).collect();
    while let Some((folder, owner)) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(info) = entry.metadata() else { continue };
            if info.is_dir() {
                let path = entry.path();
                let owner = owners.get(&path).unwrap_or(owner);
                folders.push((path, owner));
                continue;
            }
            if info.nlink() > 1 && !linked.insert((info.dev(), info.ino())) {
                continue;
            }
            let (thread, part) = owner;
            part.count(each.entry(*thread).or_default(), info.blocks() * BLOCK);
        }
    }
    each
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_folder_counts_once_for_what_made_it() {
        let all = meh_testing::Folder::new();
        let (thread, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let phone = || "phone".to_owned();
        let folders = [
            ("worktrees/fix", thread, Part::Worktree),
            ("files/fix", thread, Part::Files),
            ("data/fix/phone", thread, Part::KeptBy(phone())),
            ("data/fix/phone/cache", thread, Part::MadeBy(phone())),
            ("devices/one", thread, Part::MadeBy(phone())),
            ("worktrees/other", other, Part::Worktree),
        ];
        let big = vec![7; 1_000_000];
        for (path, _, _) in &folders {
            std::fs::create_dir_all(all.join(path)).unwrap();
            std::fs::write(all.join(path).join("big"), &big).unwrap();
        }
        let tree = all.join("worktrees/fix");
        std::fs::create_dir_all(tree.join("target")).unwrap();
        std::fs::hard_link(tree.join("big"), tree.join("target/big")).unwrap();
        std::fs::create_dir_all(all.join("worktrees/left")).unwrap();

        let owners = folders.map(|(path, thread, part)| (all.join(path), (thread, part)));
        let each = sizes(&owners.into());
        let mb = |bytes: u64| (bytes + 500_000) / 1_000_000;
        let its = &each[&thread];
        assert_eq!((mb(its.worktree_bytes), mb(its.files_bytes)), (1, 1));
        let phone = its.extensions["phone"];
        assert_eq!((mb(phone.goes_bytes), mb(phone.stays_bytes)), (2, 1));
        assert_eq!(mb(each[&other].all_bytes()), 1);
        assert_eq!(each.len(), 2);
    }
}
