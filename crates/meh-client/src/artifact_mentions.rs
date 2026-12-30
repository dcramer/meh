use crate::{artifact_store::thread_artifacts, project_name, spaces};
use meh_link::api::Index;
use meh_proto::{
    id::{LivingArtifactId, ThreadId},
    living_artifact::{LivingArtifactScope, LivingArtifactSummary},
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
    pub artifact: LivingArtifactId,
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
    pub artifact: LivingArtifactId,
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

pub fn format_mention(summary: &LivingArtifactSummary) -> String {
    format!("@{}{MARKER_PREFIX}{}] ", summary.name, summary.id)
}

pub fn scope_label(index: &Index, scope: LivingArtifactScope) -> String {
    match scope {
        LivingArtifactScope::Thread(thread) => index
            .threads
            .get(&thread)
            .map(|listed| {
                let title = listed.summary.title.trim();
                if title.is_empty() {
                    "Thread".to_owned()
                } else {
                    format!("Thread · {title}")
                }
            })
            .unwrap_or_else(|| "Thread".to_owned()),
        LivingArtifactScope::Space(space) => index
            .spaces
            .get(&space)
            .map(|its| format!("Space · {}", its.name))
            .unwrap_or_else(|| "Space".to_owned()),
        LivingArtifactScope::Project(project) => {
            format!("Project · {}", project_name(index, project))
        }
        LivingArtifactScope::Global => "Global".to_owned(),
    }
}

pub fn scoped_artifacts(index: &Index, context: MentionContext) -> Vec<&LivingArtifactSummary> {
    match context {
        MentionContext::Thread(thread) => thread_artifacts(index, thread),
        MentionContext::Target(ThreadTarget::Project(project)) => {
            let mut rows: Vec<&LivingArtifactSummary> = index
                .living_artifacts
                .values()
                .filter(|summary| {
                    summary.archived_at_ms.is_none()
                        && summary.scope == LivingArtifactScope::Project(project)
                })
                .collect();
            rows.sort_by(|a, b| {
                b.updated_at_ms
                    .cmp(&a.updated_at_ms)
                    .then_with(|| a.id.cmp(&b.id))
            });
            rows
        }
        MentionContext::Target(ThreadTarget::Space(space)) => {
            if !spaces::is_shown(index, ThreadTarget::Space(space)) {
                return vec![];
            }
            let linked = index.spaces.get(&space).map(|s| &s.linked_projects);
            let mut rows: Vec<(u8, &LivingArtifactSummary)> = index
                .living_artifacts
                .values()
                .filter(|summary| summary.archived_at_ms.is_none())
                .filter_map(|summary| match summary.scope {
                    LivingArtifactScope::Space(id) if id == space => Some((0, summary)),
                    LivingArtifactScope::Project(p)
                        if linked.is_some_and(|set| set.contains(&p)) =>
                    {
                        Some((1, summary))
                    }
                    _ => None,
                })
                .collect();
            rows.sort_by(|(ra, a), (rb, b)| {
                ra.cmp(rb)
                    .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
                    .then_with(|| a.id.cmp(&b.id))
            });
            rows.into_iter().map(|(_, s)| s).collect()
        }
        MentionContext::Target(ThreadTarget::Chat(_)) => vec![],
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
    let mut ranked: Vec<(u8, &LivingArtifactSummary)> = scoped_artifacts(index, context)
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
            scope_label: scope_label(index, summary.scope),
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
        if let Ok(artifact) = id_raw.parse::<LivingArtifactId>()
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
        id::{DeviceId, ProfileId, ProjectId},
        living_artifact::LivingArtifactKind,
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
        let art = LivingArtifactId::made_at(5);
        let summary = LivingArtifactSummary {
            id: art,
            kind: LivingArtifactKind::Widget,
            scope: LivingArtifactScope::Project(project),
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
        index.living_artifacts.insert(art, summary.clone());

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
    }
}
