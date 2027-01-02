use crate::{artifact_menu, icons, view::Context};
use meh_client::{
    client_state::ClientState,
    extensions::{InSidebar, Listed as ListedPage, Pages},
    overview::icon_or_puzzle,
    project_name, sidebar,
};
use meh_link::api::Index;
use meh_phone_api::{
    ArtifactOverflowAction, HiddenRows, MoveDirection, PinnedArtifact, RowMove, SidebarArtifact,
    SidebarPage, SidebarPageGroup, SidebarRow, SidebarSection, ThreadArtifactItem,
    ThreadArtifactsSheet, UnreadTone,
};
use meh_proto::{
    artifact::ArtifactSummary,
    id::{ProjectId, ThreadId},
    thread::State,
    ui::{PageUnread, Tone},
};

pub struct SidebarPages {
    pub pinned: Vec<SidebarPage>,
    pub groups: Vec<SidebarPageGroup>,
    pub unpinned_unread: Option<UnreadTone>,
}

impl SidebarPages {
    pub fn of(index: &Index, here: Option<ProjectId>, last_project: Option<ProjectId>) -> Self {
        let all = Pages::of(index, here);
        let its = InSidebar::new(index, &all, last_project);
        let project = its.project.map(|id| project_name(index, id));
        let groups = [
            ("Across your projects".to_owned(), &its.of_accounts),
            (
                format!("In {}", project.unwrap_or_default()),
                &its.of_a_project,
            ),
        ];
        let groups = groups.into_iter().map(|(name, pages)| SidebarPageGroup {
            name,
            pages: pages.iter().filter_map(page_of).collect(),
        });
        Self {
            pinned: its.pinned().filter_map(page_of).collect(),
            groups: groups.filter(|group| !group.pages.is_empty()).collect(),
            unpinned_unread: its.unpinned_unread().map(unread_tone),
        }
    }
}

fn unread_tone(unread: PageUnread) -> UnreadTone {
    match unread.tone {
        Some(Tone::Bad) => UnreadTone::Bad,
        Some(Tone::Warn) => UnreadTone::Warn,
        Some(Tone::Good) => UnreadTone::Good,
        None | Some(Tone::Unknown) => UnreadTone::News,
    }
}

fn page_of(its: &ListedPage) -> Option<SidebarPage> {
    let (extension_id, page) = (its.extension, its.page);
    let project = match its.place {
        sidebar::Place::Extension(project, ..) => Some(project),
        sidebar::Place::PageOfAccount(..) => None,
        _ => return None,
    };
    Some(SidebarPage {
        id: match page {
            None => extension_id.to_string(),
            Some(page) => format!("{extension_id}/{page}"),
        },
        extension_id,
        page,
        project,
        name: its.name.clone(),
        by: Some(its.by.clone()).filter(|by| !by.is_empty()),
        icon: icon_or_puzzle(&its.icon).to_owned(),
        is_pinned: its.is_pinned,
        unread: its.unread.map(unread_tone),
    })
}

pub fn sections(
    board: &ClientState,
    ctx: &Context<'_>,
    can_operate: bool,
    now: u64,
) -> Vec<SidebarSection> {
    let sections = sidebar::sections(&board.index, ctx.showing, now).into_iter();
    let sections = sections.map(|section| {
        let id = section.group.id().to_string();
        let (can_reorder, count) = (board.can_reorder(&section), section.rows.len());
        let rows = section.rows.into_iter().enumerate().map(|(at, row)| {
            let moves = match can_reorder {
                true => moves(at, count),
                false => vec![],
            };
            row_of(board, ctx, &id, row, moves, can_operate)
        });
        let rows = rows.collect();
        let hides = section.hides.filter(|hidden| hidden.state.is_for_you());
        SidebarSection {
            name: section.name.to_string(),
            is_folded: section.is_folded,
            hides: hides.map(|hidden| HiddenRows {
                state: hidden.state,
                says: hidden.says.to_string(),
            }),
            rows,
            id,
        }
    });
    sections.collect()
}

fn moves(at: usize, count: usize) -> Vec<RowMove> {
    let all = [
        (MoveDirection::Up, "Move up", at > 0),
        (MoveDirection::Down, "Move down", at + 1 < count),
    ];
    let all = all.into_iter().filter(|(_, _, can_go)| *can_go);
    let all = all.map(|(direction, words, _)| RowMove {
        direction,
        words: words.to_owned(),
    });
    all.collect()
}

fn row_of(
    board: &ClientState,
    ctx: &Context<'_>,
    section: &str,
    row: sidebar::Row,
    moves: Vec<RowMove>,
    can_operate: bool,
) -> SidebarRow {
    let (index, thread) = (&board.index, row.thread);
    let is_active = ctx.showing.is_thread_artifacts_active(index, thread);
    let is_space = row.space.is_some();
    let is_expanded = ctx
        .showing
        .is_artifacts_expanded(thread, is_space, is_active);
    let artifacts = row.artifacts.iter().map(|its| {
        let summary = index.artifacts.get(&its.id);
        let menu = summary.map(|its| artifact_menu::of_row(index, its, can_operate));
        SidebarArtifact {
            id: its.id,
            name: its.name.clone(),
            icon: its.icon.clone(),
            has_errors: its.has_errors,
            menu: menu.unwrap_or_default(),
        }
    });
    let artifacts: Vec<_> = artifacts.collect();
    let artifact_overflow =
        sidebar::artifact_overflow(artifacts.len(), row.total_artifacts).map(|its| match its {
            sidebar::ArtifactOverflow::ShowMore(count) => ArtifactOverflowAction::ShowMore {
                count: u32::try_from(count).unwrap_or(u32::MAX),
            },
            sidebar::ArtifactOverflow::ShowLess => ArtifactOverflowAction::ShowLess,
            sidebar::ArtifactOverflow::ShowAll(total) => ArtifactOverflowAction::ShowAll {
                total: u32::try_from(total).unwrap_or(u32::MAX),
            },
        });
    SidebarRow {
        id: format!("row:{section}:{thread}"),
        thread,
        state: row.state,
        is_working: row.state == State::Working && ctx.synced && !ctx.disconnected,
        is_for_you: row.state.is_for_you(),
        aloud: aloud(&row),
        project_icon: match &row.space {
            Some(space) => icons::of_space(&space.icon),
            None => icons::of_project(&row.project_icon),
        },
        moves,
        adopters: board.adopters(thread).into_iter().collect(),
        artifacts,
        total_artifacts: u32::try_from(row.total_artifacts).unwrap_or(u32::MAX),
        shows_artifacts: row.total_artifacts > 0 && is_expanded,
        artifact_overflow,
        title: row.title,
        asks: row.asks,
        detail: row.detail,
        pr: row.pr.map(icons::of_pull_requests),
    }
}

pub fn thread_artifacts_sheet(
    board: &ClientState,
    thread: ThreadId,
    can_operate: bool,
) -> Option<ThreadArtifactsSheet> {
    let index = &board.index;
    let listed = index.threads.get(&thread)?;
    let artifacts = meh_client::artifact_store::thread_artifacts_filtered(index, thread, true)
        .into_iter()
        .map(|summary| ThreadArtifactItem {
            id: summary.id,
            name: summary.name.clone(),
            icon: summary.icon.as_deref().unwrap_or("layout-grid").to_owned(),
            has_errors: summary.has_errors,
            is_archived: summary.archived_at_ms.is_some(),
            menu: artifact_menu::of_row(index, summary, can_operate),
        })
        .collect();
    Some(ThreadArtifactsSheet {
        thread,
        title: listed.summary.title.clone(),
        artifacts,
    })
}

fn aloud(row: &sidebar::Row) -> String {
    let mut words = row.title.clone();
    if row.space.is_some() {
        words.push_str(", space");
    } else if !row.project_name.is_empty() {
        words.push_str(", in ");
        words.push_str(&row.project_name);
    }
    for detail in [row.says, row.asks.as_deref().unwrap_or_default()] {
        if !detail.is_empty() {
            words.push_str(", ");
            words.push_str(detail);
        }
    }
    words
}

pub fn pinned_artifacts(index: &Index, can_operate: bool) -> Vec<PinnedArtifact> {
    let pinned = index.state.artifacts_pinned.iter();
    let pinned = pinned.filter(|(_, is_pinned)| **is_pinned);
    let pinned = pinned.filter_map(|(id, _)| index.artifacts.get(id));
    let mut pinned: Vec<&ArtifactSummary> =
        pinned.filter(|its| its.archived_at_ms.is_none()).collect();
    pinned.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    let pinned = pinned.into_iter().map(|its| PinnedArtifact {
        id: its.id,
        name: its.name.clone(),
        icon: its.icon.as_deref().unwrap_or("layout-grid").to_owned(),
        menu: artifact_menu::of_row(index, its, can_operate),
    });
    pinned.collect()
}
