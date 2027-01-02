use crate::{
    actions::{Act, Goes},
    artifact_store::{can_undo_move, moved_toast, owner_display_name},
    link::{Asked, BoxFuture, Link},
};
use meh_link::{
    api::{
        Endpoint, ErrorCode, Index,
        artifacts::{DeleteArtifact, ManageArtifact, ManageArtifactAction},
    },
    client::ClientError,
};
use meh_proto::{
    artifact::ArtifactSummary,
    id::{ArtifactId, ThreadId},
};
use serde::{Deserialize, Serialize};
use std::mem::discriminant;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactCommand {
    pub artifact: ArtifactId,
    pub does: ArtifactChange,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactChange {
    Move {
        from: ThreadId,
        thread: ThreadId,
        expected_generation: u64,
    },
    Archive,
    Restore,
    Rename {
        name: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "meh_proto::compat_serde::double_option"
        )]
        icon: Option<Option<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub says: String,
    pub undo: Option<Undo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Undo {
    pub command: ArtifactCommand,
    pub says: String,
}

pub const CANT_UNDO: &str = "This action can no longer be undone.";

impl ArtifactCommand {
    pub fn new(artifact: ArtifactId, does: ArtifactChange) -> Self {
        Self { artifact, does }
    }

    pub fn moves(index: &Index, artifact: ArtifactId, thread: ThreadId) -> Option<Self> {
        let now = index.artifacts.get(&artifact)?;
        let does = ArtifactChange::Move {
            from: now.owner,
            thread,
            expected_generation: now.ownership_generation,
        };
        Some(Self::new(artifact, does))
    }

    pub fn renames(artifact: ArtifactId, name: String) -> Self {
        Self::new(
            artifact,
            ArtifactChange::Rename {
                name,
                icon: None,
                was: None,
            },
        )
    }

    pub fn updates(artifact: ArtifactId, name: String, icon: Option<Option<String>>) -> Self {
        Self::updates_seen(artifact, name, icon, None)
    }

    pub fn updates_seen(
        artifact: ArtifactId,
        name: String,
        icon: Option<Option<String>>,
        was: Option<String>,
    ) -> Self {
        Self::new(artifact, ArtifactChange::Rename { name, icon, was })
    }

    pub fn seen_in(mut self, index: &Index) -> Self {
        if let ArtifactChange::Rename { was, .. } = &mut self.does
            && was.is_none()
        {
            *was = index
                .artifacts
                .get(&self.artifact)
                .map(|now| now.name.clone());
        }
        self
    }

    pub fn whatever_it_was(mut self) -> Self {
        if let ArtifactChange::Rename { was, .. } = &mut self.does {
            *was = None;
        }
        self
    }

    pub fn is_same_kind_as(&self, other: &Self) -> bool {
        self.artifact == other.artifact && discriminant(&self.does) == discriminant(&other.does)
    }

    pub fn has_happened(&self, error: &ClientError) -> bool {
        let is_gone = matches!(
            error,
            ClientError::Refused {
                code: ErrorCode::Gone,
                ..
            }
        );
        is_gone && self.does == ArtifactChange::Delete
    }

    pub fn changes(&self, index: &Index) -> bool {
        let before = index.artifacts.get(&self.artifact);
        before.is_some_and(|before| self.applied(index, before, 0).as_ref() != Some(before))
    }

    pub fn applied(
        &self,
        index: &Index,
        before: &ArtifactSummary,
        at_ms: u64,
    ) -> Option<ArtifactSummary> {
        let mut after = before.clone();
        match &self.does {
            ArtifactChange::Move {
                from,
                thread,
                expected_generation,
            } => {
                let can_move = before.archived_at_ms.is_none()
                    && before.owner == *from
                    && before.ownership_generation == *expected_generation;
                if can_move && before.owner != *thread {
                    after.owner = *thread;
                    after.ownership_generation += 1;
                    after.is_sandboxed |= is_sandboxed(index, *thread);
                }
            }
            ArtifactChange::Archive => {
                after.archived_at_ms.get_or_insert(at_ms);
            }
            ArtifactChange::Restore => after.archived_at_ms = None,
            ArtifactChange::Rename { name, icon, .. } => {
                after.name.clone_from(name);
                if let Some(next_icon) = icon {
                    after.icon.clone_from(next_icon);
                }
            }
            ArtifactChange::Delete => return None,
        }
        if after != *before {
            after.updated_at_ms = after.updated_at_ms.max(at_ms);
        }
        Some(after)
    }

    pub fn receipt(&self, index: &Index) -> Option<Receipt> {
        let before = index.artifacts.get(&self.artifact)?;
        let (says, undo) = match &self.does {
            ArtifactChange::Move {
                thread,
                expected_generation,
                ..
            } => {
                let after_is_sandboxed = before.is_sandboxed || is_sandboxed(index, *thread);
                let says = moved_toast(index, *thread);
                let says = match after_is_sandboxed && !before.is_sandboxed {
                    true => format!("{says} (sandboxed)"),
                    false => says,
                };
                let can_undo =
                    can_undo_move(index, before.owner, before.is_sandboxed, after_is_sandboxed);
                let back = ArtifactChange::Move {
                    from: *thread,
                    thread: before.owner,
                    expected_generation: expected_generation + 1,
                };
                let from = owner_display_name(index, before.owner);
                let undo = can_undo.then(|| (back, format!("Moved back to {from}")));
                (says, undo)
            }
            ArtifactChange::Archive => (
                format!("Archived {}", before.name),
                Some((ArtifactChange::Restore, "Restored artifact".to_owned())),
            ),
            ArtifactChange::Restore => ("Restored artifact".to_owned(), None),
            ArtifactChange::Rename { .. } => return None,
            ArtifactChange::Delete => ("Deleted artifact".to_owned(), None),
        };
        let undo = undo.map(|(does, says)| Undo {
            command: Self::new(self.artifact, does),
            says,
        });
        Some(Receipt { says, undo })
    }

    pub fn didnt_happen(&self, index: &Index) -> String {
        let name = index.artifacts.get(&self.artifact);
        let it = name.map_or_else(|| "that artifact".into(), |its| format!("“{}”", its.name));
        let did = match self.does {
            ArtifactChange::Move { .. } => "move",
            ArtifactChange::Archive => "archive",
            ArtifactChange::Restore => "restore",
            ArtifactChange::Rename { icon: Some(_), .. } => "update",
            ArtifactChange::Rename { icon: None, .. } => "rename",
            ArtifactChange::Delete => "delete",
        };
        format!("Couldn't {did} {it}")
    }

    pub fn can_work_again(&self, index: &Index, error: &ClientError) -> bool {
        let is_certain = matches!(error, ClientError::Refused { code, .. } if code.is_certain());
        !is_certain && self.changes(index)
    }

    #[expect(clippy::disallowed_methods, reason = "it's shown already")]
    pub fn send(self, link: &Link) -> Asked<()> {
        let artifact = self.artifact;
        let action = match self.does {
            ArtifactChange::Move {
                thread,
                expected_generation,
                ..
            } => ManageArtifactAction::Move {
                thread,
                expected_generation,
            },
            ArtifactChange::Archive => ManageArtifactAction::Archive,
            ArtifactChange::Restore => ManageArtifactAction::RestoreArchived,
            ArtifactChange::Rename { name, icon, was } => {
                ManageArtifactAction::Rename { name, icon, was }
            }
            ArtifactChange::Delete => return link.set(DeleteArtifact { artifact }),
        };
        link.set(ManageArtifact { artifact, action })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreArtifact {
    pub artifact: ArtifactId,
    pub version: u64,
    pub expected_version: u64,
    pub with_state_rev: Option<u64>,
}

impl Act for RestoreArtifact {
    type Answer = ArtifactSummary;

    const NAME: &'static str = <ManageArtifact as Endpoint>::NAME;

    fn same_as(&self) -> Option<String> {
        Some(format!("{self:?}"))
    }

    fn to(&self, _: &Index) -> String {
        format!("restore version {}", self.version)
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<ArtifactSummary, ClientError>> {
        let (version, expected_version) = (self.version, self.expected_version);
        let action = match self.with_state_rev {
            Some(expected_state_rev) => ManageArtifactAction::RestoreCheckpoint {
                version,
                expected_version,
                expected_state_rev,
            },
            None => ManageArtifactAction::RestoreVersion {
                version,
                expected_version,
            },
        };
        let artifact = self.artifact;
        Box::pin(async move { goes.tell(ManageArtifact { artifact, action }).await })
    }
}

fn is_sandboxed(index: &Index, thread: ThreadId) -> bool {
    let listed = index.threads.get(&thread);
    listed.is_some_and(|listed| listed.summary.is_sandboxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        client_state::{ClientState, tests::board},
        sidebar::tests::Bench,
    };
    use meh_link::api::News;
    use meh_proto::artifact::ArtifactKind;

    fn id() -> ArtifactId {
        format!("{:026}", 7).parse().unwrap()
    }

    fn summary(owner: ThreadId) -> ArtifactSummary {
        ArtifactSummary {
            id: id(),
            kind: ArtifactKind::Widget,
            owner,
            owner_device: None,
            ownership_generation: 3,
            name: "Board".into(),
            icon: None,
            latest_version: 1,
            state_schema_version: 1,
            state_rev: 0,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: 1,
            updated_at_ms: 1,
            archived_at_ms: None,
        }
    }

    fn asks(does: ArtifactChange) -> ArtifactCommand {
        ArtifactCommand::new(id(), does)
    }

    fn shown(board: &ClientState) -> &ArtifactSummary {
        &board.index.artifacts[&id()]
    }

    fn hears(board: &mut ClientState, summary: Option<ArtifactSummary>) {
        board.hears(News::Artifact {
            artifact: id(),
            summary: summary.map(Box::new),
        });
    }

    #[tokio::test]
    async fn each_change_shows_at_once_and_what_changes_nothing_isnt_sent() {
        let mut bench = Bench::new();
        let owner = bench.thread("Here", |_| {});
        bench.index.artifacts.insert(id(), summary(owner));
        let (mut board, _happened) = board(bench);

        let named = ArtifactCommand::renames(id(), "Plan".into());
        assert_eq!(
            board.change_artifact(named.clone()),
            None,
            "it shows itself"
        );
        assert_eq!(shown(&board).name, "Plan");
        assert_eq!(board.artifact(id()).unwrap().name, "Plan");
        assert!(!named.changes(&board.index));

        let archived = board
            .change_artifact(asks(ArtifactChange::Archive))
            .unwrap();
        assert!(shown(&board).archived_at_ms.is_some());
        assert_eq!(archived.says, "Archived Plan");
        let again = board.change_artifact(asks(ArtifactChange::Archive));
        assert_eq!(again, None);
        let undo = archived.undo.unwrap();
        assert_eq!(undo.says, "Restored artifact");
        assert!(board.change_artifact(undo.command).is_some());
        assert_eq!(shown(&board).archived_at_ms, None);

        let deleted = board.change_artifact(asks(ArtifactChange::Delete)).unwrap();
        assert_eq!(
            (deleted.says.as_str(), deleted.undo),
            ("Deleted artifact", None)
        );
        assert!(board.index.is_deleting_artifact(id()));
        hears(&mut board, None);
        assert!(
            !board.index.is_deleting_artifact(id()),
            "it's gone for real"
        );
    }

    #[tokio::test]
    async fn a_move_and_its_undo_follow_each_other() {
        let mut bench = Bench::new();
        let [from, to] = ["From", "To"].map(|name| bench.thread(name, |_| {}));
        bench.index.artifacts.insert(id(), summary(from));
        let (mut board, _happened) = board(bench);
        let moves = |from, thread, expected_generation| {
            asks(ArtifactChange::Move {
                from,
                thread,
                expected_generation,
            })
        };
        assert_eq!(
            board.change_artifact(moves(from, to, 2)),
            None,
            "it moved since"
        );
        let moved = board.change_artifact(moves(from, to, 3)).unwrap();
        assert_eq!(moved.says, "Moved to To");
        assert_eq!(
            (shown(&board).owner, shown(&board).ownership_generation),
            (to, 4)
        );
        let undo = moved.undo.unwrap();
        assert_eq!(
            (&undo.command, undo.says.as_str()),
            (&moves(to, from, 4), "Moved back to From")
        );
        assert!(board.change_artifact(undo.command).is_some());
        assert_eq!(
            (shown(&board).owner, shown(&board).ownership_generation),
            (from, 5)
        );
    }

    #[tokio::test]
    async fn a_move_into_the_sandbox_says_so_and_cant_be_undone() {
        let mut bench = Bench::new();
        let from = bench.thread("From", |_| {});
        let to = bench.thread("To", |_| {});
        bench
            .index
            .threads
            .get_mut(&to)
            .unwrap()
            .summary
            .is_sandboxed = true;
        bench.index.artifacts.insert(id(), summary(from));
        let (mut board, _happened) = board(bench);
        let moved = board.change_artifact(asks(ArtifactChange::Move {
            from,
            thread: to,
            expected_generation: 3,
        }));
        let moved = moved.unwrap();
        assert_eq!(
            (moved.says.as_str(), moved.undo),
            ("Moved to To (sandboxed)", None)
        );
        assert!(shown(&board).is_sandboxed);
    }

    #[test]
    fn two_versions_are_never_taken_for_one_restore() {
        let restores = |version, expected_version, with_state_rev| RestoreArtifact {
            artifact: id(),
            version,
            expected_version,
            with_state_rev,
        };
        let all = [
            restores(2, 4, None),
            restores(3, 4, None),
            restores(2, 5, None),
            restores(2, 4, Some(1)),
        ];
        let different: std::collections::BTreeSet<_> = all.iter().map(Act::same_as).collect();
        assert_eq!(different.len(), all.len());
        assert_eq!(restores(2, 4, None).same_as(), all[0].same_as());
    }

    #[test]
    fn only_what_may_still_work_is_offered_again() {
        let mut bench = Bench::new();
        let owner = bench.thread("Here", |_| {});
        bench.index.artifacts.insert(id(), summary(owner));
        let refused = |code| ClientError::Refused {
            code,
            message: "no".into(),
        };
        let archive = asks(ArtifactChange::Archive);
        assert!(archive.can_work_again(&bench.index, &refused(ErrorCode::Offline)));
        assert!(!archive.can_work_again(&bench.index, &refused(ErrorCode::MovedOn)));
        bench.index.artifacts.clear();
        assert!(!archive.can_work_again(&bench.index, &refused(ErrorCode::Offline)));
    }

    #[test]
    fn updates_detects_icon_only_changes_and_preserves_untouched_icon() {
        let mut bench = Bench::new();
        let owner = bench.thread("Here", |_| {});
        let mut item = summary(owner);
        let original_name = item.name.clone();
        item.icon = Some("table".to_owned());
        bench.index.artifacts.insert(id(), item);

        let unchanged = ArtifactCommand::updates(id(), original_name.clone(), None);
        assert!(!unchanged.changes(&bench.index));

        let name_only = ArtifactCommand::updates(id(), "Ops Board".to_owned(), None);
        assert!(name_only.changes(&bench.index));
        let applied = name_only
            .applied(&bench.index, &bench.index.artifacts[&id()], 42)
            .unwrap();
        assert_eq!(applied.name, "Ops Board");
        assert_eq!(applied.icon.as_deref(), Some("table"));

        let icon_only =
            ArtifactCommand::updates(id(), original_name.clone(), Some(Some("rocket".to_owned())));
        assert!(icon_only.changes(&bench.index));
        let applied = icon_only
            .applied(&bench.index, &bench.index.artifacts[&id()], 42)
            .unwrap();
        assert_eq!(applied.name, original_name);
        assert_eq!(applied.icon.as_deref(), Some("rocket"));
        assert_eq!(
            icon_only.didnt_happen(&bench.index),
            format!("Couldn't update “{original_name}”")
        );

        let clear_icon = ArtifactCommand::updates(id(), original_name, Some(None));
        assert!(clear_icon.changes(&bench.index));
        let applied = clear_icon
            .applied(&bench.index, &bench.index.artifacts[&id()], 42)
            .unwrap();
        assert_eq!(applied.icon, None);
    }
}
