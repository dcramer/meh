use crate::{
    artifact_mentions::format_mention,
    drafts::{Drafts, Of},
};
use meh_link::api::Index;
use meh_proto::{
    artifact::{ArtifactMessageOrigin, ArtifactScope, ArtifactSummary},
    event::{ReplyTarget, ReplyTo},
    id::{ArtifactId, SpaceId, ThreadId},
    thread::ThreadTarget,
};

pub const READ_ONLY_REASON: &str = "This app can only read threads";
pub const DRAFT_BLOCKED_REASON: &str = "Send or clear your draft first.";
pub const REPLACE_NEW_DRAFT_QUESTION: &str = "Replace your draft in New thread?";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtifactComposeAction {
    Ask,
    Send { text: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposeTarget {
    Thread {
        thread: ThreadId,
        open_artifact: bool,
    },
    NewThread(Option<ThreadTarget>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadEffect {
    SetReply(ReplyTo),
    FocusOnly,
    Prefill {
        origin: ArtifactMessageOrigin,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewThreadEffect {
    Mention {
        text: String,
    },
    Prefill {
        origin: ArtifactMessageOrigin,
        text: String,
        append_if_same: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposePlan {
    Thread {
        thread: ThreadId,
        open_artifact: bool,
        effect: ThreadEffect,
    },
    NewThread {
        target: Option<ThreadTarget>,
        effect: NewThreadEffect,
    },
    ConfirmReplaceNew {
        target: Option<ThreadTarget>,
        effect: NewThreadEffect,
    },
    Refused {
        reason: &'static str,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplicitReplyCheck {
    Allow,
    FocusOnly,
    Blocked(&'static str),
}

pub fn thread_is_composable(index: &Index, thread: ThreadId) -> bool {
    let Some(listed) = index.threads.get(&thread) else {
        return false;
    };
    if listed.summary.has_expired() {
        return false;
    }
    if let Some(space_id) = listed.target.space() {
        let Some(space) = index.spaces.get(&space_id) else {
            return false;
        };
        if space.unavailable || space.deleting {
            return false;
        }
    }
    true
}

fn single_linked_project(index: &Index, space: SpaceId) -> Option<ThreadTarget> {
    index.spaces.get(&space).and_then(|sp| {
        (sp.linked_projects.len() == 1)
            .then(|| sp.linked_projects.iter().next().copied())
            .flatten()
            .map(ThreadTarget::Project)
    })
}

fn fallback_for_thread(index: &Index, thread: ThreadId) -> Option<ThreadTarget> {
    let listed = index.threads.get(&thread)?;
    match listed.target {
        ThreadTarget::Project(pid) => Some(ThreadTarget::Project(pid)),
        ThreadTarget::Space(sid) => single_linked_project(index, sid),
        ThreadTarget::Chat(_) => None,
    }
}

fn fallback_for_summary(index: &Index, summary: Option<&ArtifactSummary>) -> Option<ThreadTarget> {
    match summary?.scope {
        ArtifactScope::Project(pid) => Some(ThreadTarget::Project(pid)),
        ArtifactScope::Space(sid) => single_linked_project(index, sid),
        ArtifactScope::Thread(tid) => fallback_for_thread(index, tid),
        ArtifactScope::Global => None,
    }
}

pub fn resolve_target(
    index: &Index,
    current_thread: Option<ThreadId>,
    summary: Option<&ArtifactSummary>,
) -> ComposeTarget {
    if let Some(thread) = current_thread {
        if thread_is_composable(index, thread) {
            return ComposeTarget::Thread {
                thread,
                open_artifact: false,
            };
        }
        return ComposeTarget::NewThread(
            fallback_for_thread(index, thread).or_else(|| fallback_for_summary(index, summary)),
        );
    }

    match summary.map(|s| s.scope) {
        Some(ArtifactScope::Space(space_id)) => {
            if let Some(space) = index.spaces.get(&space_id)
                && !space.deleting
                && !space.unavailable
                && thread_is_composable(index, space.thread_id)
            {
                return ComposeTarget::Thread {
                    thread: space.thread_id,
                    open_artifact: true,
                };
            }
            ComposeTarget::NewThread(single_linked_project(index, space_id))
        }
        Some(ArtifactScope::Thread(thread_id)) => {
            if thread_is_composable(index, thread_id) {
                return ComposeTarget::Thread {
                    thread: thread_id,
                    open_artifact: true,
                };
            }
            ComposeTarget::NewThread(fallback_for_thread(index, thread_id))
        }
        Some(ArtifactScope::Project(project_id)) => {
            ComposeTarget::NewThread(Some(ThreadTarget::Project(project_id)))
        }
        Some(ArtifactScope::Global) | None => ComposeTarget::NewThread(None),
    }
}

#[expect(clippy::too_many_arguments, reason = "pure shared compose planner")]
pub fn plan(
    index: &Index,
    drafts: &Drafts,
    can_operate: bool,
    current_thread: Option<ThreadId>,
    artifact: ArtifactId,
    name: &str,
    action: ArtifactComposeAction,
    has_arriving: impl Fn(&Of) -> bool,
) -> ComposePlan {
    if !can_operate {
        return ComposePlan::Refused {
            reason: READ_ONLY_REASON,
        };
    }

    let summary = index.artifacts.get(&artifact);
    let resolved_name = if name.trim().is_empty() {
        summary.map(|s| s.name.as_str()).unwrap_or("Artifact")
    } else {
        name
    };

    match resolve_target(index, current_thread, summary) {
        ComposeTarget::Thread {
            thread,
            open_artifact,
        } => {
            let of = Of::Thread(thread);
            let has_files = !drafts.attached(&of).is_empty() || has_arriving(&of);
            let existing_reply = drafts.reply_to(&of);
            let existing_origin = drafts.artifact_origin(&of);

            match action {
                ArtifactComposeAction::Ask => {
                    if let Some(origin) = existing_origin {
                        if origin.artifact == artifact {
                            return ComposePlan::Thread {
                                thread,
                                open_artifact,
                                effect: ThreadEffect::FocusOnly,
                            };
                        }
                        return ComposePlan::Refused {
                            reason: DRAFT_BLOCKED_REASON,
                        };
                    }
                    ComposePlan::Thread {
                        thread,
                        open_artifact,
                        effect: ThreadEffect::SetReply(ReplyTo::artifact(
                            artifact,
                            resolved_name.to_owned(),
                        )),
                    }
                }
                ArtifactComposeAction::Send { text } => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        return ComposePlan::Refused {
                            reason: "Message cannot be empty",
                        };
                    }
                    let reply_blocks = existing_reply.is_some_and(
                        |r| !matches!(&r.to, ReplyTarget::Artifact { id, .. } if *id == artifact),
                    );
                    let origin_blocks = existing_origin.is_some_and(|o| o.artifact != artifact);
                    if has_files || reply_blocks || origin_blocks {
                        return ComposePlan::Refused {
                            reason: DRAFT_BLOCKED_REASON,
                        };
                    }
                    ComposePlan::Thread {
                        thread,
                        open_artifact,
                        effect: ThreadEffect::Prefill {
                            origin: ArtifactMessageOrigin {
                                artifact,
                                name: resolved_name.to_owned(),
                            },
                            text: trimmed.to_owned(),
                        },
                    }
                }
            }
        }
        ComposeTarget::NewThread(target) => {
            let of = Of::New;
            let existing_text = drafts.text(&of).trim();
            let has_files = !drafts.attached(&of).is_empty() || has_arriving(&of);
            let existing_reply = drafts.reply_to(&of);
            let existing_origin = drafts.artifact_origin(&of);

            match action {
                ArtifactComposeAction::Ask => {
                    let mention = summary.map(format_mention).unwrap_or_default();
                    let already_same_mention = !mention.is_empty()
                        && existing_text == mention.trim()
                        && !has_files
                        && existing_reply.is_none()
                        && existing_origin.is_none();
                    let has_unrelated = !already_same_mention
                        && (!existing_text.is_empty()
                            || has_files
                            || existing_reply.is_some()
                            || existing_origin.is_some());
                    let effect = NewThreadEffect::Mention { text: mention };
                    if has_unrelated {
                        ComposePlan::ConfirmReplaceNew { target, effect }
                    } else {
                        ComposePlan::NewThread { target, effect }
                    }
                }
                ArtifactComposeAction::Send { text } => {
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        return ComposePlan::Refused {
                            reason: "Message cannot be empty",
                        };
                    }
                    let same_artifact_only = existing_origin
                        .is_some_and(|o| o.artifact == artifact)
                        && !has_files
                        && existing_reply.is_none();
                    let has_unrelated = !same_artifact_only
                        && (!existing_text.is_empty()
                            || has_files
                            || existing_reply.is_some()
                            || existing_origin.is_some());
                    let effect = NewThreadEffect::Prefill {
                        origin: ArtifactMessageOrigin {
                            artifact,
                            name: resolved_name.to_owned(),
                        },
                        text: trimmed.to_owned(),
                        append_if_same: same_artifact_only,
                    };
                    if has_unrelated {
                        ComposePlan::ConfirmReplaceNew { target, effect }
                    } else {
                        ComposePlan::NewThread { target, effect }
                    }
                }
            }
        }
    }
}

pub fn check_explicit_reply(drafts: &Drafts, of: &Of, reply_to: &ReplyTo) -> ExplicitReplyCheck {
    let Some(origin) = drafts.artifact_origin(of) else {
        return ExplicitReplyCheck::Allow;
    };
    let same_artifact = matches!(
        &reply_to.to,
        ReplyTarget::Artifact { id, .. } if *id == origin.artifact
    );
    if same_artifact {
        ExplicitReplyCheck::FocusOnly
    } else {
        ExplicitReplyCheck::Blocked(DRAFT_BLOCKED_REASON)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drafts::Brings;
    use meh_link::api::{Listed, SpaceSummary};
    use meh_proto::{
        artifact::ArtifactKind,
        id::{ChatId, DeviceId, MessageId, ProfileId, ProjectId},
    };
    use std::collections::BTreeSet;

    fn make_thread(target: ThreadTarget, expired: bool) -> Listed {
        let mut summary = meh_testing::thread_summary("Thread", ProfileId::made_at(1), 1);
        summary.expired_at_ms = expired.then_some(1);
        Listed::new(DeviceId::made_at(1), target, summary)
    }

    fn make_space(
        thread_id: ThreadId,
        linked_projects: &[ProjectId],
        unavailable: bool,
        deleting: bool,
    ) -> SpaceSummary {
        SpaceSummary {
            thread_id,
            owner_device_id: DeviceId::made_at(1),
            name: "Songs of Syx".into(),
            group: None,
            icon: None,
            linked_projects: linked_projects.iter().copied().collect::<BTreeSet<_>>(),
            inputs_rev: 1,
            has_begun: true,
            unavailable,
            deleting,
            memory_hash: None,
            files_rev: 1,
        }
    }

    fn make_artifact(id: ArtifactId, name: &str, scope: ArtifactScope) -> ArtifactSummary {
        ArtifactSummary {
            id,
            kind: ArtifactKind::Widget,
            name: name.into(),
            icon: None,
            scope,
            latest_version: 1,
            state_rev: 0,
            state_schema_version: 1,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: 1,
            updated_at_ms: 1,
            archived_at_ms: None,
        }
    }

    #[test]
    fn read_only_refuses_send_and_ask() {
        let mut index = Index::default();
        let tid = ThreadId::made_at(10);
        let art = ArtifactId::made_at(20);
        index.threads.insert(
            tid,
            make_thread(ThreadTarget::Chat(ChatId::made_at(1)), false),
        );
        index
            .artifacts
            .insert(art, make_artifact(art, "Map", ArtifactScope::Thread(tid)));
        let drafts = Drafts::memory();

        assert_eq!(
            plan(
                &index,
                &drafts,
                false,
                Some(tid),
                art,
                "Map",
                ArtifactComposeAction::Send {
                    text: "sync".into()
                },
                |_| false,
            ),
            ComposePlan::Refused {
                reason: READ_ONLY_REASON
            }
        );
        assert_eq!(
            plan(
                &index,
                &drafts,
                false,
                Some(tid),
                art,
                "Map",
                ArtifactComposeAction::Ask,
                |_| false,
            ),
            ComposePlan::Refused {
                reason: READ_ONLY_REASON
            }
        );
    }

    #[test]
    fn standalone_routing_matrix_covers_all_scopes_and_unavailable_spaces() {
        let mut index = Index::default();
        let proj_a = ProjectId::made_at(1);
        let proj_b = ProjectId::made_at(2);
        let space_ok = SpaceId::made_at(3);
        let space_unavail = SpaceId::made_at(4);
        let space_del = SpaceId::made_at(5);
        let space_multi = SpaceId::made_at(6);
        let space_missing = SpaceId::made_at(7);

        let tid_ok = ThreadId::made_at(10);
        let tid_unavail = ThreadId::made_at(11);
        let tid_del = ThreadId::made_at(12);
        let tid_multi = ThreadId::made_at(13);
        let tid_expired = ThreadId::made_at(14);

        index
            .threads
            .insert(tid_ok, make_thread(ThreadTarget::Space(space_ok), false));
        index.threads.insert(
            tid_unavail,
            make_thread(ThreadTarget::Space(space_unavail), false),
        );
        index
            .threads
            .insert(tid_del, make_thread(ThreadTarget::Space(space_del), false));
        index.threads.insert(
            tid_multi,
            make_thread(ThreadTarget::Space(space_multi), true),
        );
        index.threads.insert(
            tid_expired,
            make_thread(ThreadTarget::Project(proj_a), true),
        );

        index
            .spaces
            .insert(space_ok, make_space(tid_ok, &[proj_a], false, false));
        index.spaces.insert(
            space_unavail,
            make_space(tid_unavail, &[proj_a], true, false),
        );
        index
            .spaces
            .insert(space_del, make_space(tid_del, &[proj_a], false, true));
        index.spaces.insert(
            space_multi,
            make_space(tid_multi, &[proj_a, proj_b], false, false),
        );

        let art_space = make_artifact(
            ArtifactId::made_at(30),
            "Map",
            ArtifactScope::Space(space_ok),
        );
        assert_eq!(
            resolve_target(&index, None, Some(&art_space)),
            ComposeTarget::Thread {
                thread: tid_ok,
                open_artifact: true
            }
        );

        let art_unavail = make_artifact(
            ArtifactId::made_at(31),
            "Map",
            ArtifactScope::Space(space_unavail),
        );
        assert_eq!(
            resolve_target(&index, None, Some(&art_unavail)),
            ComposeTarget::NewThread(Some(ThreadTarget::Project(proj_a)))
        );

        let art_del = make_artifact(
            ArtifactId::made_at(32),
            "Map",
            ArtifactScope::Space(space_del),
        );
        assert_eq!(
            resolve_target(&index, None, Some(&art_del)),
            ComposeTarget::NewThread(Some(ThreadTarget::Project(proj_a)))
        );

        let art_multi = make_artifact(
            ArtifactId::made_at(33),
            "Map",
            ArtifactScope::Space(space_multi),
        );
        assert_eq!(
            resolve_target(&index, None, Some(&art_multi)),
            ComposeTarget::NewThread(None)
        );

        let art_missing = make_artifact(
            ArtifactId::made_at(34),
            "Map",
            ArtifactScope::Space(space_missing),
        );
        assert_eq!(
            resolve_target(&index, None, Some(&art_missing)),
            ComposeTarget::NewThread(None)
        );

        let art_exp = make_artifact(
            ArtifactId::made_at(35),
            "Map",
            ArtifactScope::Thread(tid_expired),
        );
        assert_eq!(
            resolve_target(&index, Some(tid_expired), Some(&art_exp)),
            ComposeTarget::NewThread(Some(ThreadTarget::Project(proj_a)))
        );

        let art_proj = make_artifact(
            ArtifactId::made_at(36),
            "Map",
            ArtifactScope::Project(proj_b),
        );
        assert_eq!(
            resolve_target(&index, None, Some(&art_proj)),
            ComposeTarget::NewThread(Some(ThreadTarget::Project(proj_b)))
        );
        let art_global = make_artifact(ArtifactId::made_at(37), "Map", ArtifactScope::Global);
        assert_eq!(
            resolve_target(&index, None, Some(&art_global)),
            ComposeTarget::NewThread(None)
        );
    }

    #[test]
    fn thread_draft_blocking_and_one_chip_rules() {
        let mut index = Index::default();
        let tid = ThreadId::made_at(10);
        let art_a = ArtifactId::made_at(20);
        let art_b = ArtifactId::made_at(21);
        index.threads.insert(
            tid,
            make_thread(ThreadTarget::Chat(ChatId::made_at(2)), false),
        );
        index.artifacts.insert(
            art_a,
            make_artifact(art_a, "Map", ArtifactScope::Thread(tid)),
        );
        index.artifacts.insert(
            art_b,
            make_artifact(art_b, "Army", ArtifactScope::Thread(tid)),
        );

        let of = Of::Thread(tid);

        let mut drafts = Drafts::memory();
        drafts.types(&of, "existing note", 1);
        assert!(matches!(
            plan(
                &index,
                &drafts,
                true,
                Some(tid),
                art_a,
                "Map",
                ArtifactComposeAction::Send {
                    text: "sync".into()
                },
                |_| false,
            ),
            ComposePlan::Thread {
                effect: ThreadEffect::Prefill { .. },
                ..
            }
        ));

        assert_eq!(
            plan(
                &index,
                &drafts,
                true,
                Some(tid),
                art_a,
                "Map",
                ArtifactComposeAction::Send {
                    text: "sync".into()
                },
                |it| *it == of,
            ),
            ComposePlan::Refused {
                reason: DRAFT_BLOCKED_REASON
            }
        );

        let mut with_file = Drafts::memory();
        let brought = with_file
            .keeper()
            .keep("pic.png", Brings::Bytes(vec![1, 2, 3]), 2)
            .unwrap();
        with_file.attaches(&of, brought, 2);
        assert_eq!(
            plan(
                &index,
                &with_file,
                true,
                Some(tid),
                art_a,
                "Map",
                ArtifactComposeAction::Send {
                    text: "sync".into()
                },
                |_| false,
            ),
            ComposePlan::Refused {
                reason: DRAFT_BLOCKED_REASON
            }
        );

        let mut with_same_reply = Drafts::memory();
        with_same_reply.set_reply_to(&of, Some(ReplyTo::artifact(art_a, "Map".into())), 3);
        assert!(matches!(
            plan(
                &index,
                &with_same_reply,
                true,
                Some(tid),
                art_a,
                "Map",
                ArtifactComposeAction::Send {
                    text: "sync".into()
                },
                |_| false,
            ),
            ComposePlan::Thread {
                effect: ThreadEffect::Prefill { .. },
                ..
            }
        ));

        let mut with_msg_reply = Drafts::memory();
        with_msg_reply.set_reply_to(
            &of,
            Some(ReplyTo::message(
                MessageId::made_at(99),
                1,
                String::new(),
                false,
            )),
            3,
        );
        assert_eq!(
            plan(
                &index,
                &with_msg_reply,
                true,
                Some(tid),
                art_a,
                "Map",
                ArtifactComposeAction::Send {
                    text: "sync".into()
                },
                |_| false,
            ),
            ComposePlan::Refused {
                reason: DRAFT_BLOCKED_REASON
            }
        );

        let mut with_origin_a = Drafts::memory();
        with_origin_a.prefill_artifact_message(
            &of,
            ArtifactMessageOrigin {
                artifact: art_a,
                name: "Map".into(),
            },
            "sync",
            4,
        );
        assert_eq!(
            plan(
                &index,
                &with_origin_a,
                true,
                Some(tid),
                art_a,
                "Map",
                ArtifactComposeAction::Ask,
                |_| false,
            ),
            ComposePlan::Thread {
                thread: tid,
                open_artifact: false,
                effect: ThreadEffect::FocusOnly,
            }
        );

        assert_eq!(
            plan(
                &index,
                &with_origin_a,
                true,
                Some(tid),
                art_b,
                "Army",
                ArtifactComposeAction::Ask,
                |_| false,
            ),
            ComposePlan::Refused {
                reason: DRAFT_BLOCKED_REASON
            }
        );
        assert_eq!(
            check_explicit_reply(
                &with_origin_a,
                &of,
                &ReplyTo::message(MessageId::made_at(99), 1, String::new(), false),
            ),
            ExplicitReplyCheck::Blocked(DRAFT_BLOCKED_REASON)
        );
        assert_eq!(
            check_explicit_reply(&with_origin_a, &of, &ReplyTo::artifact(art_a, "Map".into())),
            ExplicitReplyCheck::FocusOnly
        );
    }

    #[test]
    fn new_thread_unrelated_and_attachment_only_drafts_trigger_confirm() {
        let mut index = Index::default();
        let art = ArtifactId::made_at(40);
        index
            .artifacts
            .insert(art, make_artifact(art, "Map", ArtifactScope::Global));

        let mut drafts = Drafts::memory();
        let brought = drafts
            .keeper()
            .keep("notes.txt", Brings::Bytes(b"abc".to_vec()), 1)
            .unwrap();
        drafts.attaches(&Of::New, brought, 1);

        assert!(matches!(
            plan(
                &index,
                &drafts,
                true,
                None,
                art,
                "Map",
                ArtifactComposeAction::Send {
                    text: "sync".into()
                },
                |_| false,
            ),
            ComposePlan::ConfirmReplaceNew {
                target: None,
                effect: NewThreadEffect::Prefill { .. },
            }
        ));
        assert!(matches!(
            plan(
                &index,
                &drafts,
                true,
                None,
                art,
                "Map",
                ArtifactComposeAction::Ask,
                |_| false,
            ),
            ComposePlan::ConfirmReplaceNew {
                target: None,
                effect: NewThreadEffect::Mention { .. },
            }
        ));
    }
}
