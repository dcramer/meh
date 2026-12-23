use gpui_kit::*;
use meh_proto::ui::View;
use std::{cell::Cell, rc::Rc};

pub const HEIGHT: f32 = 19.;

#[derive(Clone, Default)]
pub struct Line {
    at: Option<(String, u32)>,
    is_in_view: Rc<Cell<bool>>,
    pub list: UniformListScrollHandle,
}

impl Line {
    pub fn show_in(&mut self, view: &View) {
        let at = first_in(view);
        if self.at != at {
            *self = Self {
                at,
                ..Self::default()
            };
        }
    }

    pub fn is_at(&self, path: &str, line: u32) -> bool {
        self.at
            .as_ref()
            .is_some_and(|at| *at == (path.to_owned(), line))
    }

    pub fn brings_into_view(&self, count: usize, panel: &ScrollHandle) -> Option<impl IntoElement> {
        let (_, line) = self.at.as_ref().filter(|_| !self.is_in_view.get())?;
        let row = (*line as usize).min(count).saturating_sub(1);
        let (panel, list) = (panel.clone(), self.list.0.borrow().base_handle.clone());
        let is_in_view = self.is_in_view.clone();
        let look = move |lines: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            is_in_view.set(true);
            let [inner, by] = way_to(row, count, lines, panel.bounds());
            list.set_offset(point(px(0.), -inner));
            panel.set_offset(panel.offset() - point(px(0.), by));
            window.on_next_frame(|window, _| window.refresh());
        };
        Some(canvas(look, |_, (), _, _| {}).absolute().inset_0())
    }
}

fn first_in(view: &View) -> Option<(String, u32)> {
    match view {
        View::Code { path, line, .. } => Some((path.clone(), (*line)?)),
        View::Column { children } => children.iter().find_map(first_in),
        _ => None,
    }
}

fn way_to(row: usize, count: usize, lines: Bounds<Pixels>, panel: Bounds<Pixels>) -> [Pixels; 2] {
    let middle = px((row as f32 + 0.5) * HEIGHT);
    let hidden = (px(count as f32 * HEIGHT) - lines.size.height).max(px(0.));
    let inner = (middle - lines.size.height / 2.).clamp(px(0.), hidden);
    let by = lines.top() + middle - inner - panel.center().y;
    [inner, by]
}

#[cfg(test)]
mod tests {
    use super::{HEIGHT, Line, way_to};
    use gpui_kit::{Bounds, point, px, size};
    use meh_proto::ui::View;

    fn code(path: &str, line: Option<u32>) -> View {
        View::Code {
            path: path.into(),
            text: String::new(),
            line,
            saves: false,
        }
    }

    #[test]
    fn a_line_ends_up_in_the_middle_of_the_panel_however_long_the_file_is() {
        let panel = Bounds::new(point(px(0.), px(80.)), size(px(400.), px(600.)));
        for (row, count) in [(0, 40), (39, 40), (40, 300), (299, 300), (9000, 20000)] {
            let shown = px((count as f32 * HEIGHT).min(2400.));
            let lines = Bounds::new(point(px(0.), px(110.)), size(px(400.), shown));
            let [inner, by] = way_to(row, count, lines, panel);
            let line = lines.top() + px((row as f32 + 0.5) * HEIGHT) - inner;
            assert!(line > lines.top() && line < lines.bottom(), "{row}");
            assert_eq!(line - by, panel.center().y, "{row}");
        }
    }

    #[test]
    fn a_file_drawn_again_stays_where_you_scrolled_it() {
        let mut line = Line::default();
        line.show_in(&code("a.rs", Some(4)));
        assert!(line.is_at("a.rs", 4) && !line.is_at("b.rs", 4));
        line.is_in_view.set(true);
        let children = vec![code("b.rs", None), code("a.rs", Some(4))];
        line.show_in(&View::Column { children });
        assert!(line.is_in_view.get());
        line.show_in(&code("a.rs", Some(5)));
        assert!(!line.is_in_view.get());
        line.show_in(&code("a.rs", None));
        assert!(line.at.is_none());
    }
}
