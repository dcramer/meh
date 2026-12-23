use crate::{
    desk::Desk,
    habitat::{LivesIn, measured, sandbox::room::Room},
    home::Home,
    worker::WorkerError,
};
use meh_link::disk::{Own, Taken};
use meh_proto::id::ThreadId;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
};

const DATABASES: [&str; 3] = ["threads.db", "output.db", "previews.db"];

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
        let (files, rooms) = (self.home().files(), self.home().rooms());
        let mut owners = Owners::new();
        for (thread, tree, lives_in) in self.worker().look_up(|reads| reads.worktrees())? {
            if lives_in != LivesIn::Folder {
                owners.insert(measured(&tree), (thread, Part::Worktree));
            }
            owners.insert(files.of(thread), (thread, Part::Files));
            owners.insert(Room::of(&rooms, thread).folder(), (thread, Part::Worktree));
        }
        let find = self.finds_what_extensions_leave();
        let home = self.home().clone();
        let measuring = move || {
            owners.extend(find());
            measure(&home, &owners)
        };
        let (each, own) = meh_telemetry::blocking(measuring).await?;
        self.has_measured_folders(each, own);
        Ok(())
    }
}

fn measure(home: &Home, owners: &Owners) -> (BTreeMap<ThreadId, Taken>, Own) {
    let is_within_another = |path: &PathBuf| {
        let mut above = path.ancestors().skip(1);
        above.any(|above| owners.contains_key(above))
    };
    let roots = owners.iter().filter(|(path, _)| !is_within_another(path));
    let roots = roots.map(|(path, owner)| (path.clone(), owner)).collect();
    let (mut each, mut own) = (BTreeMap::<_, Taken>::new(), Own::default());
    let mut walk = Walk::default();
    walk.goes_through(
        roots,
        |path, owner| Some(owners.get(path).unwrap_or(owner)),
        |(thread, part), bytes| part.count(each.entry(*thread).or_default(), bytes),
    );
    walk.goes_through(
        vec![(home.0.clone(), None)],
        |path, kept| match owners.contains_key(path) {
            true => None,
            false => Some(kept.or_else(|| Some(Kept::of(path)))),
        },
        |kept, bytes| *kept.unwrap_or(Kept::Other).of_all(&mut own) += bytes,
    );
    (each, own)
}

#[derive(Default)]
struct Walk {
    linked: HashSet<(u64, u64)>,
}

impl Walk {
    fn goes_through<T: Copy>(
        &mut self,
        mut folders: Vec<(PathBuf, T)>,
        whose: impl Fn(&Path, T) -> Option<T>,
        mut count: impl FnMut(T, u64),
    ) {
        const BLOCK: u64 = 512;
        while let Some((folder, owner)) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let (Ok(info), path) = (entry.metadata(), entry.path()) else {
                    continue;
                };
                let Some(owner) = whose(&path, owner) else {
                    continue;
                };
                if info.is_dir() {
                    folders.push((path, owner));
                } else if info.nlink() < 2 || self.linked.insert((info.dev(), info.ino())) {
                    count(owner, info.blocks() * BLOCK);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Kept {
    Worktrees,
    Repositories,
    Conversations,
    Agents,
    Accounts,
    Updates,
    Other,
}

impl Kept {
    fn of(path: &Path) -> Self {
        let name = path.file_name().and_then(|name| name.to_str());
        match name.unwrap_or_default() {
            "worktrees" | "chats" | "rooms" => Self::Worktrees,
            "repositories" | "stores" => Self::Repositories,
            "agents" => Self::Agents,
            "accounts" => Self::Accounts,
            "updates" | "builds" => Self::Updates,
            name if DATABASES.iter().any(|its| name.starts_with(its)) => Self::Conversations,
            _ => Self::Other,
        }
    }

    fn of_all(self, own: &mut Own) -> &mut u64 {
        match self {
            Self::Worktrees => &mut own.worktrees_bytes,
            Self::Repositories => &mut own.repositories_bytes,
            Self::Conversations => &mut own.conversations_bytes,
            Self::Agents => &mut own.agents_bytes,
            Self::Accounts => &mut own.accounts_bytes,
            Self::Updates => &mut own.updates_bytes,
            Self::Other => &mut own.other_bytes,
        }
    }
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
            ("rooms/other", other, Part::Worktree),
            ("rooms/other/in/work", other, Part::Worktree),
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
        for (path, size) in [
            ("output.db", 1),
            ("threads.db-wal", 1),
            ("agents/one/program", 3),
            ("updates/before/threads.db", 4),
            ("builds/mehd", 1),
            ("extensions/installed/program", 6),
            ("gateway.db", 1),
        ] {
            std::fs::create_dir_all(all.join(path).parent().unwrap()).unwrap();
            std::fs::write(all.join(path), vec![7; size * 1_000_000]).unwrap();
        }
        std::fs::write(all.join("worktrees/left/big"), &big).unwrap();
        for path in ["rooms/left", "stores/api"] {
            std::fs::create_dir_all(all.join(path)).unwrap();
            std::fs::write(all.join(path).join("big"), &big).unwrap();
        }

        let (each, own) = measure(&Home(all.to_path_buf()), &owners.into());
        let mb = |bytes: u64| (bytes + 500_000) / 1_000_000;
        assert_eq!(mb(own.worktrees_bytes), 2, "two that no thread has");
        assert_eq!((mb(own.conversations_bytes), mb(own.agents_bytes)), (2, 3));
        assert_eq!((mb(own.updates_bytes), mb(own.other_bytes)), (5, 7));
        assert_eq!((own.accounts_bytes, mb(own.repositories_bytes)), (0, 1));
        let its = &each[&thread];
        assert_eq!((mb(its.worktree_bytes), mb(its.files_bytes)), (1, 1));
        let phone = its.extensions["phone"];
        assert_eq!((mb(phone.goes_bytes), mb(phone.stays_bytes)), (2, 1));
        assert_eq!(mb(each[&other].all_bytes()), 2, "its sandbox too");
        assert_eq!(each.len(), 2);
    }
}
