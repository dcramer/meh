use crate::rows::scrolls_by_page;
use gpui_kit::{component::scroll::ScrollableElement as _, *};

const DRAWN_BEYOND_THE_EDGES: Pixels = px(400.);

pub struct LongList {
    drawn: ListState,
    count: usize,
    chosen: Option<usize>,
}

impl LongList {
    pub fn new(count: usize, lines_below: usize) -> Self {
        let lines = count + lines_below;
        Self {
            drawn: ListState::new(lines, ListAlignment::Top, DRAWN_BEYOND_THE_EDGES),
            count,
            chosen: None,
        }
    }

    pub fn with_new_above(before: &Self, new: usize, count: usize) -> Self {
        let mut list = Self::new(count, 0);
        let moved = |row: usize| Some(row + new).filter(|row| *row < count);
        list.chosen = before.chosen.and_then(moved);
        let mut top = before.drawn.logical_scroll_top();
        let has_scrolled = top.item_ix > 0 || top.offset_in_item > px(0.);
        if let Some(row) = moved(top.item_ix).filter(|_| has_scrolled) {
            top.item_ix = row;
            list.drawn.scroll_to(top);
        }
        list
    }

    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    pub fn step(&mut self, by: isize) {
        let next = match self.chosen {
            None => usize::try_from(by - 1).ok(),
            Some(at) => at.checked_add_signed(by),
        };
        if let Some(next) = next.filter(|at| *at < self.count) {
            self.chosen = Some(next);
            self.drawn.scroll_to_reveal_item(next);
        }
    }

    pub fn is_another_height(&self, row: usize) {
        self.drawn.remeasure_items(row..row + 1);
    }

    pub fn scrolls_by_page(&self, event: &KeyDownEvent) -> bool {
        scrolls_by_page(&self.drawn, event)
    }

    pub fn render(
        &self,
        row: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Div {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list(self.drawn.clone(), row).size_full())
            .vertical_scrollbar(&self.drawn)
    }
}
