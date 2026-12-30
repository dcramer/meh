use crate::{
    habitat::{HabitatLocation, sandbox::layout::SandboxLayout, worktree_path},
    local_device::LocalDevice,
    store::{StoreError, output::expiry::output_sizes_in},
    worker::WorkerError,
};
use meh_daemon_common::home::Home;
use meh_link::storage_usage::{HostStorage, ThreadStorage, drop_the_smallest_records};
use meh_proto::id::ThreadId;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
};

const CONVERSATIONS: &str = "threads.db";
const OUTPUT: [&str; 2] = ["output.db", "previews.db"];
const SHORTEST_SESSION: usize = 16;
const MOST_WITH_JUST_A_RECORD: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Worktree,
    Files,
    Sessions,
    MadeBy(String),
    KeptBy(String),
}

pub type Owners = HashMap<PathBuf, (ThreadId, Part)>;

impl Part {
    fn count(&self, taken: &mut ThreadStorage, bytes: u64) {
        match self {
            Self::Worktree => taken.worktree_bytes += bytes,
            Self::Files => taken.files_bytes += bytes,
            Self::Sessions => taken.sessions_bytes += bytes,
            Self::MadeBy(id) => {
                taken.extensions.entry(id.clone()).or_default().goes_bytes += bytes;
            }
            Self::KeptBy(id) => {
                taken.extensions.entry(id.clone()).or_default().stays_bytes += bytes;
            }
        }
    }
}

#[derive(Default)]
struct Sessions {
    of: HashMap<String, ThreadId>,
    lengths: BTreeSet<usize>,
}

impl Sessions {
    fn new(all: impl IntoIterator<Item = (String, ThreadId)>) -> Self {
        let all = all.into_iter();
        let of: HashMap<_, _> = all
            .filter(|(session, _)| session.len() >= SHORTEST_SESSION)
            .collect();
        let lengths = of.keys().map(String::len).collect();
        Self { of, lengths }
    }

    fn whose(&self, path: &Path) -> Option<ThreadId> {
        let name = path.file_name()?.to_str()?;
        self.lengths.iter().find_map(|length| {
            let starts = 0..=name.len().checked_sub(*length)?;
            let mut within = starts.filter_map(|at| name.get(at..at + length));
            within.find_map(|its| self.of.get(its).copied())
        })
    }
}

#[derive(Default)]
struct Records {
    sessions: Sessions,
    folders_of_the_person: BTreeSet<PathBuf>,
    output: BTreeMap<ThreadId, u64>,
}

impl LocalDevice {
    pub(super) async fn measure_folders(&self) -> Result<(), WorkerError> {
        let (files, sandboxes) = (self.home().files(), self.home().sandboxes());
        let mut owners = Owners::new();
        for (thread, tree, lives_in) in self.worker().look_up(|reads| reads.worktrees())? {
            if !lives_in.is_plain_folder() {
                owners.insert(worktree_path(&tree), (thread, Part::Worktree));
            }
            owners.insert(files.of(thread), (thread, Part::Files));
            let layout = match &lives_in {
                HabitatLocation::Sandbox(instance) => instance.layout.clone(),
                _ => SandboxLayout::for_thread(&sandboxes, thread),
            };
            owners.insert(layout.root(), (thread, Part::Worktree));
            owners.insert(layout.agent_dir(), (thread, Part::Sessions));
        }
        let find = self.finds_what_extensions_leave();
        let home = self.home().clone();
        let mut records = Records {
            sessions: Sessions::new(self.worker().look_up(|reads| reads.sessions())?),
            folders_of_the_person: self.folders_of_the_person(),
            ..Records::default()
        };
        let measuring = move || {
            owners.extend(find());
            records.output = output_sizes_in(&home.0).map_err(StoreError::Output)?;
            Ok::<_, StoreError>(measure(&home, &owners, &records))
        };
        let (each, own) = meh_telemetry::blocking(measuring).await??;
        self.has_measured_folders(each, own);
        Ok(())
    }
}

fn measure(
    home: &Home,
    owners: &Owners,
    records: &Records,
) -> (BTreeMap<ThreadId, ThreadStorage>, HostStorage) {
    let is_within_another = |path: &PathBuf| {
        let mut above = path.ancestors().skip(1);
        above.any(|above| owners.contains_key(above))
    };
    let roots = owners.iter().filter(|(path, _)| !is_within_another(path));
    let roots = roots.map(|(path, owner)| (path.clone(), owner)).collect();
    let (mut each, mut own) = (BTreeMap::<_, ThreadStorage>::new(), HostStorage::default());
    let mut walk = Walk::default();
    walk.goes_through(
        roots,
        |path, owner| Some(owners.get(path).unwrap_or(owner)),
        |(thread, part), bytes| part.count(each.entry(*thread).or_default(), bytes),
    );
    walk.goes_through(
        vec![(home.0.clone(), None)],
        |path, of| match of {
            _ if owners.contains_key(path) => None,
            None => Some(Some(Of::Meh(Kept::of(path)))),
            Some(Of::Meh(Kept::Accounts)) => {
                Some(records.sessions.whose(path).map(Of::Session).or(of))
            }
            _ => Some(of),
        },
        |of, bytes| match of.unwrap_or(Of::Meh(Kept::Other)) {
            Of::Session(thread) => each.entry(thread).or_default().sessions_bytes += bytes,
            Of::Meh(kept) => *kept.of_all(&mut own) += bytes,
        },
    );
    walk.goes_through(
        outside(&home.0, &records.folders_of_the_person),
        |path, session| Some(session.or_else(|| records.sessions.whose(path))),
        |session, bytes| {
            if let Some(thread) = session {
                each.entry(thread).or_default().sessions_bytes += bytes;
            }
        },
    );
    for (thread, bytes) in &records.output {
        each.entry(*thread).or_default().output_bytes = *bytes;
    }
    own.conversations_bytes += own.output_bytes;
    own.sessions_bytes = each.values().map(|its| its.sessions_bytes).sum();
    own.accounts_bytes += own.sessions_bytes;
    drop_the_smallest_records(&mut each, MOST_WITH_JUST_A_RECORD);
    (each, own)
}

fn outside(home: &Path, folders: &BTreeSet<PathBuf>) -> Vec<(PathBuf, Option<ThreadId>)> {
    let Ok(home) = home.canonicalize() else {
        return vec![];
    };
    let real = folders.iter().filter_map(|it| it.canonicalize().ok());
    let is_outside = |it: &PathBuf| !it.starts_with(&home) && !home.starts_with(it);
    let all: BTreeSet<_> = real.filter(is_outside).collect();
    let is_within_another = |it: &PathBuf| it.ancestors().skip(1).any(|above| all.contains(above));
    let apart = all.iter().filter(|it| !is_within_another(it));
    apart.map(|it| (it.clone(), None)).collect()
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
enum Of {
    Meh(Kept),
    Session(ThreadId),
}

#[derive(Clone, Copy)]
enum Kept {
    Worktrees,
    Repositories,
    Conversations,
    Output,
    Agents,
    Accounts,
    Updates,
    Other,
}

impl Kept {
    fn of(path: &Path) -> Self {
        let name = path.file_name().and_then(|name| name.to_str());
        match name.unwrap_or_default() {
            "worktrees" | "chats" | "rooms" | "sandboxes" => Self::Worktrees,
            "repositories" | "stores" => Self::Repositories,
            "agents" => Self::Agents,
            "accounts" => Self::Accounts,
            "updates" | "builds" => Self::Updates,
            name if name.starts_with(CONVERSATIONS) => Self::Conversations,
            name if OUTPUT.iter().any(|its| name.starts_with(its)) => Self::Output,
            _ => Self::Other,
        }
    }

    fn of_all(self, own: &mut HostStorage) -> &mut u64 {
        match self {
            Self::Worktrees => &mut own.worktrees_bytes,
            Self::Repositories => &mut own.repositories_bytes,
            Self::Conversations => &mut own.conversations_bytes,
            Self::Output => &mut own.output_bytes,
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
        let all = meh_testing::TestDir::new();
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
            ("rooms/other/in/home/agent", other, Part::Sessions),
            ("sandboxes/new", thread, Part::Worktree),
            ("sandboxes/new/guest/home/agent", thread, Part::Sessions),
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
        for path in ["rooms/left", "sandboxes/left", "stores/api"] {
            std::fs::create_dir_all(all.join(path)).unwrap();
            std::fs::write(all.join(path).join("big"), &big).unwrap();
        }

        let (each, own) = measure(
            &Home(all.to_path_buf()),
            &owners.into(),
            &Records::default(),
        );
        let mb = |bytes: u64| (bytes + 500_000) / 1_000_000;
        assert_eq!(mb(own.worktrees_bytes), 3, "three that no thread has");
        assert_eq!((mb(own.conversations_bytes), mb(own.output_bytes)), (2, 1));
        assert_eq!((mb(own.agents_bytes), mb(own.sessions_bytes)), (3, 2));
        assert_eq!((mb(own.updates_bytes), mb(own.other_bytes)), (5, 7));
        assert_eq!((mb(own.accounts_bytes), mb(own.repositories_bytes)), (2, 1));
        let its = &each[&thread];
        assert_eq!(
            (
                mb(its.worktree_bytes),
                mb(its.files_bytes),
                mb(its.sessions_bytes)
            ),
            (2, 1, 1)
        );
        let phone = its.extensions["phone"];
        assert_eq!((mb(phone.goes_bytes), mb(phone.stays_bytes)), (2, 1));
        let others = &each[&other];
        assert_eq!(
            (mb(others.worktree_bytes), mb(others.sessions_bytes)),
            (2, 1)
        );
        assert_eq!(each.len(), 2);
    }

    #[test]
    fn agents_sessions_count_for_their_thread_wherever_an_agent_keeps_them() {
        let (all, theirs) = (meh_testing::TestDir::new(), meh_testing::TestDir::new());
        let [one, two] = [1, 2].map(ThreadId::made_at);
        let earlier = "0b0e2f4e-6a51-4c55-9b0f-3d4b6f1f2a10";
        let last = "7c1d9a52-1f3e-4f0a-8a55-90c7f5d2b311";
        let other = "session-of-an-added-agent";
        let unknown = "e2f1c3d4-0000-4000-8000-000000000000";
        let files = [
            (
                all.join(format!("accounts/claude/projects/api/{earlier}.jsonl")),
                1,
            ),
            (
                all.join(format!(
                    "accounts/claude/projects/api/{last}/subagents/a.jsonl"
                )),
                2,
            ),
            (
                all.join(format!("accounts/pi/sessions/2026-{other}.jsonl")),
                4,
            ),
            (
                all.join(format!("accounts/codex/sessions/rollout-é-{unknown}.jsonl")),
                8,
            ),
            (all.join("accounts/codex/a/short.jsonl"), 16),
            (all.join(format!("repositories/api/{last}")), 32),
            (theirs.join(format!("projects/api/{last}.jsonl")), 1),
            (theirs.join(format!("projects/api/{unknown}.jsonl")), 2),
        ];
        for (path, size) in &files {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![7; size * 1_000_000]).unwrap();
        }
        let sessions = [(earlier, one), (last, one), (other, two), ("short", two)];
        let sessions = sessions.map(|(session, thread)| (session.to_owned(), thread));
        let links = meh_testing::TestDir::new();
        let link = |to: &Path, at: &str| std::os::unix::fs::symlink(to, links.join(at)).unwrap();
        link(&all.join("accounts/claude"), "claude");
        link(all.parent().unwrap(), "above");
        let mut records = Records {
            sessions: Sessions::new(sessions),
            folders_of_the_person: [
                all.join("accounts/claude"),
                links.join("claude"),
                links.join("above"),
                theirs.to_path_buf(),
                theirs.join("projects"),
                theirs.join("not-there"),
            ]
            .into(),
            output: [(two, 5_000_000)].into(),
        };
        let home = Home(all.to_path_buf());
        let (each, own) = measure(&home, &Owners::new(), &records);
        let mb = |bytes: u64| (bytes + 500_000) / 1_000_000;
        let sizes = |its: &ThreadStorage| (mb(its.sessions_bytes), mb(its.output_bytes));
        assert_eq!((sizes(&each[&one]), sizes(&each[&two])), ((4, 0), (4, 5)));
        assert_eq!((mb(own.sessions_bytes), mb(own.accounts_bytes)), (8, 32));
        assert_eq!(mb(own.repositories_bytes), 32);
        assert_eq!(each[&two].temporary_bytes(), 0);

        let many = 3..13 + MOST_WITH_JUST_A_RECORD as u64;
        let many: Vec<_> = many.map(ThreadId::made_at).collect();
        let sizes = many.iter().copied().zip(1..);
        records.output = sizes.map(|(it, at)| (it, at * 10_000_000)).collect();
        let owners = [(all.join("repositories"), (one, Part::Worktree))].into();
        let (each, _) = measure(&home, &owners, &records);
        let kept: Vec<_> = each.keys().copied().collect();
        let wanted: Vec<_> = std::iter::once(one).chain(many[10..].to_vec()).collect();
        assert_eq!(kept, wanted, "one with a worktree, and the biggest without");
    }
}
