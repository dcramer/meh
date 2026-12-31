use crate::{artifact_store::thread_artifacts, spaces};
use meh_link::api::Index;
use meh_proto::{
    artifact::ArtifactSummary,
    id::{ArtifactId, ThreadId},
    thread::ThreadTarget,
};
use std::ops::Range;

const MAX_CHOICES: usize = 8;
const MARKER_PREFIX: &str = " [artifact:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MentionContext {
    Thread(ThreadId),
    Target(ThreadTarget),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionChoice {
    pub artifact: ArtifactId,
    pub name: String,
    pub icon: String,
    pub scope_label: String,
    pub written: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionMenu {
    pub place: Range<usize>,
    pub choices: Vec<MentionChoice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionToken {
    pub range: Range<usize>,
    pub artifact: ArtifactId,
    pub label: String,
}

pub fn active_range(text: &str, cursor: usize) -> Option<(Range<usize>, &str)> {
    let cursor = cursor.min(text.len());
    if !text.is_char_boundary(cursor) {
        return None;
    }
    let before = &text[..cursor];
    let at = before.rfind('@')?;
    if at > 0 {
        let prev = before[..at].chars().next_back()?;
        if !prev.is_whitespace() && !matches!(prev, '(' | '[' | '{' | '"' | '\'') {
            return None;
        }
    }
    let query = &before[at + 1..];
    if query.chars().any(char::is_whitespace) || query.contains('@') {
        return None;
    }
    Some((at..cursor, query))
}

pub fn format_mention(summary: &ArtifactSummary) -> String {
    format!("@{}{MARKER_PREFIX}{}] ", summary.name, summary.id)
}

pub fn owner_label(index: &Index, owner: ThreadId) -> String {
    let root = meh_link::api::artifacts::root_of(index, owner);
    if let Some(space_id) = meh_link::api::artifacts::space_for_owner(index, root)
        && let Some(its) = index.spaces.get(&space_id)
    {
        return format!("Space · {}", its.name);
    }
    index
        .threads
        .get(&root)
        .map(|listed| {
            let title = listed.summary.title.trim();
            if title.is_empty() {
                "Thread".to_owned()
            } else {
                format!("Thread · {title}")
            }
        })
        .unwrap_or_else(|| "Thread".to_owned())
}

pub fn scoped_artifacts(index: &Index, context: MentionContext) -> Vec<&ArtifactSummary> {
    match context {
        MentionContext::Thread(thread) => thread_artifacts(index, thread),
        MentionContext::Target(ThreadTarget::Space(space)) => {
            if !spaces::is_shown(index, ThreadTarget::Space(space)) {
                return vec![];
            }
            let Some(space_thread) = index
                .spaces
                .get(&space)
                .filter(|s| !s.deleting)
                .map(|s| s.thread_id)
            else {
                return vec![];
            };
            thread_artifacts(index, space_thread)
        }
        MentionContext::Target(target @ (ThreadTarget::Project(_) | ThreadTarget::Chat(_))) => {
            let mut rows: Vec<&ArtifactSummary> = index
                .artifacts
                .values()
                .filter(|summary| {
                    summary.archived_at_ms.is_none()
                        && meh_link::api::artifacts::owner_target(
                            index,
                            meh_link::api::artifacts::root_of(index, summary.owner),
                        ) == Some(target)
                })
                .collect();
            rows.sort_by(|a, b| {
                b.updated_at_ms
                    .cmp(&a.updated_at_ms)
                    .then_with(|| a.id.cmp(&b.id))
            });
            rows
        }
    }
}

pub fn menu(
    index: &Index,
    context: MentionContext,
    text: &str,
    cursor: usize,
) -> Option<MentionMenu> {
    let (place, query) = active_range(text, cursor)?;
    let needle = query.to_ascii_lowercase();
    let mut ranked: Vec<(u8, &ArtifactSummary)> = scoped_artifacts(index, context)
        .into_iter()
        .filter_map(|summary| {
            let lower = summary.name.to_ascii_lowercase();
            if needle.is_empty() || lower.starts_with(&needle) {
                Some((0, summary))
            } else if lower.contains(&needle) {
                Some((1, summary))
            } else {
                None
            }
        })
        .collect();
    if ranked.is_empty() {
        return None;
    }
    ranked.sort_by(|(ra, a), (rb, b)| {
        ra.cmp(rb)
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
    ranked.truncate(MAX_CHOICES);
    let choices = ranked
        .into_iter()
        .map(|(_, summary)| MentionChoice {
            artifact: summary.id,
            name: summary.name.clone(),
            icon: summary
                .icon
                .clone()
                .unwrap_or_else(|| "layout-grid".to_owned()),
            scope_label: owner_label(index, summary.owner),
            written: format_mention(summary),
        })
        .collect();
    Some(MentionMenu { place, choices })
}

pub fn mention_tokens(text: &str) -> Vec<MentionToken> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let Some(rel_marker) = text[pos..].find(MARKER_PREFIX) else {
            break;
        };
        let marker_start = pos + rel_marker;
        let id_start = marker_start + MARKER_PREFIX.len();
        let Some(rel_close) = text[id_start..].find(']') else {
            break;
        };
        let id_end = id_start + rel_close;
        let id_raw = &text[id_start..id_end];
        if let Ok(artifact) = id_raw.parse::<ArtifactId>()
            && let Some(at_pos) = text[pos..marker_start].rfind('@')
        {
            let start = pos + at_pos;
            let name = text[start + 1..marker_start].trim();
            let valid_boundary = start == 0
                || text[..start].chars().next_back().is_some_and(|c| {
                    c.is_whitespace() || matches!(c, '(' | '[' | '{' | '"' | '\'')
                });
            if valid_boundary && !name.is_empty() && !name.contains('\n') {
                out.push(MentionToken {
                    range: start..id_end + 1,
                    artifact,
                    label: format!("@{name}"),
                });
                pos = id_end + 1;
                continue;
            }
        }
        pos = id_start;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::Listed;
    use meh_proto::{
        artifact::ArtifactKind,
        id::{DeviceId, ProfileId, ProjectId},
    };

    #[test]
    fn active_range_skips_emails_and_matches_artifact_queries() {
        assert_eq!(active_range("foo@bar.com", 11), None);
        assert_eq!(active_range("update @city", 12), Some((7..12, "city")));
        assert_eq!(active_range("@", 1), Some((0..1, "")));
        assert_eq!(active_range("see (@map", 9), Some((5..9, "map")));
    }

    #[test]
    fn menu_filters_scoped_artifacts_and_tokens_parse_round_trip() {
        let mut index = Index::default();
        let project = ProjectId::made_at(1);
        let thread = ThreadId::made_at(2);
        index.state.projects.insert(project, Default::default());
        index.threads.insert(
            thread,
            Listed::new(
                DeviceId::made_at(1),
                project,
                meh_testing::thread_summary("Thread", ProfileId::made_at(1), 1),
            ),
        );
        let art = ArtifactId::made_at(5);
        let summary = ArtifactSummary {
            id: art,
            kind: ArtifactKind::Widget,
            owner: thread,
            owner_device: None,
            ownership_generation: 0,
            name: "City Map".into(),
            icon: Some("map".into()),
            latest_version: 1,
            state_schema_version: 1,
            state_rev: 1,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: 1,
            updated_at_ms: 10,
            archived_at_ms: None,
        };
        index.artifacts.insert(art, summary.clone());

        let shown = menu(&index, MentionContext::Thread(thread), "check @cit", 10).unwrap();
        assert_eq!(shown.place, 6..10);
        assert_eq!(shown.choices.len(), 1);
        assert_eq!(shown.choices[0].artifact, art);
        assert_eq!(shown.choices[0].written, format_mention(&summary));

        let text = format!("Update {}please", shown.choices[0].written);
        let tokens = mention_tokens(&text);
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].artifact, art);
        assert_eq!(tokens[0].label, "@City Map");
        assert_eq!(
            &text[tokens[0].range.clone()],
            format!("@City Map [artifact:{art}]")
        );
        assert_eq!(owner_label(&index, thread), "Thread · Thread");
    }
}
