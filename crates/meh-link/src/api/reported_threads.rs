use meh_proto::{
    id::{ProjectId, ThreadId},
    thread::{Summary, ThreadTarget},
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

type Threads = BTreeMap<ThreadId, (ThreadTarget, Summary)>;

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum ReportedTarget {
    Project(ProjectId),
    Tagged(ThreadTarget),
}

impl From<ThreadTarget> for ReportedTarget {
    fn from(target: ThreadTarget) -> Self {
        match target {
            ThreadTarget::Project(id) => Self::Project(id),
            ThreadTarget::Space(_) | ThreadTarget::Chat(_) => Self::Tagged(target),
        }
    }
}

impl From<ReportedTarget> for ThreadTarget {
    fn from(target: ReportedTarget) -> Self {
        match target {
            ReportedTarget::Project(id) => Self::Project(id),
            ReportedTarget::Tagged(target) => target,
        }
    }
}

pub fn serialize<S: Serializer>(threads: &Threads, to: S) -> Result<S::Ok, S::Error> {
    let threads = threads.iter();
    to.collect_map(threads.map(|(id, (target, its))| (id, (ReportedTarget::from(*target), its))))
}

pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Threads, D::Error> {
    let threads = BTreeMap::<ThreadId, (ReportedTarget, Summary)>::deserialize(from)?;
    let threads = threads.into_iter();
    Ok(threads
        .map(|(id, (target, its))| (id, (target.into(), its)))
        .collect())
}
