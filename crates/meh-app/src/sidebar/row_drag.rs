use super::BETWEEN;
use crate::{
    shell::Shell,
    tab_drag::{DragFrom, DragKind, DraggedTab, DropTarget},
    theme::look,
};
use gpui_kit::*;
use meh_client::sidebar::{Group, Row, SidebarDrop};
use meh_link::api::SidebarItem;
use meh_proto::id::ThreadId;
use std::{cell::RefCell, rc::Rc};

const LINE: Pixels = px(2.);
const BELOW_SECTION: Pixels = px(12.);

#[derive(Clone, Copy, Debug)]
pub(crate) struct SidebarRect {
    pub(super) group: Group,
    row: Option<SidebarItem>,
    pub(super) bounds: Bounds<Pixels>,
}

pub(crate) type SidebarRects = Rc<RefCell<Vec<SidebarRect>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowDrop {
    over: Group,
    does: SidebarDrop,
}

pub(super) enum LineAt {
    Top,
    Bottom,
}

pub(super) fn line(at: LineAt, cx: &App) -> Div {
    let offset = -(BETWEEN + LINE) / 2.;
    let line = div().absolute().left_0().right_0().h(LINE);
    let line = line.rounded_full().bg(look(cx).text);
    match at {
        LineAt::Top => line.top(offset),
        LineAt::Bottom => line.bottom(offset),
    }
}

fn place_at(y: Pixels, rects: &[SidebarRect]) -> Option<(Group, Option<SidebarItem>)> {
    let is_over = |its: &&SidebarRect| {
        let bounds = its.bounds;
        its.row.is_none() && bounds.top() <= y && y < bounds.bottom() + BELOW_SECTION
    };
    let over = rects.iter().rfind(is_over)?.group;
    let mut rows = rects.iter().filter(|its| its.group == over);
    let below = rows.find(|its| its.row.is_some() && y < its.bounds.center().y);
    Some((over, below.and_then(|its| its.row)))
}

impl Shell {
    pub(super) fn make_row_drag(&self, row: &Row, window: &Window, cx: &App) -> Option<DraggedTab> {
        let hub = self.hub.read(cx);
        hub.can_drag(row).then(|| DraggedTab {
            window: window.window_handle().window_id(),
            kind: DragKind::SidebarRow {
                thread: row.thread,
                item: row.item,
                section: row.item.object().section(&hub.index),
            },
            from: DragFrom::SidebarRow,
            initial_at: None,
            title: row.title.clone(),
            draft_name: String::new(),
            pr: None,
        })
    }

    pub(super) fn dragged_item(&self, cx: &App) -> Option<SidebarItem> {
        match self.active_tab_drag(cx)?.drag.kind {
            DragKind::SidebarRow { item, .. } => Some(item),
            _ => None,
        }
    }

    pub(super) fn can_drop_row_on(&self, over: Group, cx: &App) -> bool {
        let hub = self.hub.read(cx);
        let dragged = self.dragged_item(cx);
        dragged.is_some_and(|item| hub.drop_on(&self.showing, item, over, None).is_some())
    }

    pub(super) fn row_drop_over(&self, group: Group, cx: &App) -> Option<SidebarDrop> {
        match self.active_tab_drag(cx)?.target? {
            DropTarget::SidebarRow(drop) => (drop.over == group).then_some(drop.does),
            _ => None,
        }
    }

    pub(super) fn record_rect(
        &self,
        group: Group,
        row: Option<SidebarItem>,
    ) -> impl IntoElement + use<> {
        let rects = self.sidebar_rects.clone();
        let record = move |bounds, _: &mut Window, _: &mut App| {
            rects.borrow_mut().push(SidebarRect { group, row, bounds });
        };
        canvas(record, |_, (), _, _| {}).absolute().inset_0()
    }

    pub(crate) fn row_drop_at(
        &self,
        item: SidebarItem,
        at: Point<Pixels>,
        cx: &App,
    ) -> Option<RowDrop> {
        let is_over_the_list = self.spots.has("threads", at);
        let place = is_over_the_list.then(|| place_at(at.y, &self.sidebar_rects.borrow()))?;
        let (over, before) = place?;
        let hub = self.hub.read(cx);
        let does = hub.drop_on(&self.showing, item, over, before)?;
        Some(RowDrop { over, does })
    }

    pub(crate) fn drop_row(
        &mut self,
        thread: ThreadId,
        drop: RowDrop,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.places
            .dropped(thread.to_string(), window.mouse_position());
        self.hub.update(cx, |hub, cx| match drop.does {
            SidebarDrop::Move(asked) => hub.move_in_sidebar(asked, cx),
            SidebarDrop::Pin(asked) => hub.tell(asked, cx),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const ROW: f32 = 30.;

    fn list(sections: &[(Group, &[SidebarItem])]) -> Vec<SidebarRect> {
        let mut top = 0.;
        let mut rects = vec![];
        for (group, items) in sections {
            let mut add = |row, top, height| {
                let bounds = Bounds::new(point(px(8.), px(top)), size(px(200.), px(height)));
                rects.push(SidebarRect {
                    group: *group,
                    row,
                    bounds,
                });
            };
            let height = ROW * (items.len() + 1) as f32;
            add(None, top, height);
            for (item, below) in items.iter().zip(1..) {
                add(Some(*item), top + ROW * below as f32, ROW);
            }
            top += height + f32::from(BELOW_SECTION);
        }
        rects
    }

    #[test]
    fn a_row_goes_to_the_nearest_place_in_the_section_its_over() {
        let [first, last, recent] =
            std::array::from_fn(|_| SidebarItem::Thread(ThreadId::made_at(1)));
        let rects = list(&[(Group::Pinned, &[first, last]), (Group::Recent, &[recent])]);
        let place = |y| place_at(px(y), &rects);
        let pinned = |before| Some((Group::Pinned, before));
        assert_eq!(place(-1.), None);
        assert_eq!(place(1.), pinned(Some(first)), "over the heading");
        assert_eq!(place(44.), pinned(Some(first)));
        assert_eq!(place(46.), pinned(Some(last)));
        assert_eq!(place(76.), pinned(None));
        assert_eq!(place(101.), pinned(None), "just below it");
        assert_eq!(place(103.), Some((Group::Recent, Some(recent))));
        assert_eq!(place(173.), Some((Group::Recent, None)));
        assert_eq!(place(175.), None, "past the end");
    }
}
