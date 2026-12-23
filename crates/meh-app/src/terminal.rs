use crate::{
    look::{Look, MONO, look},
    middle_click::MiddleClick as _,
    ui,
};
use alacritty_terminal::{
    event::{Event as TermEvent, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as Cell},
    selection::{Selection, SelectionType},
    term::{Config, Term, TermMode, cell::Flags},
    vte::ansi::{Color, NamedColor, Processor, Rgb},
};
use gpui_kit::*;
use meh_client::link::{Following, Link};
use meh_link::{
    api::{
        Endpoint,
        terminals::{ResizeTerminal, TerminalNews, TypeInTerminal},
    },
    pairing::Bytes,
};
use meh_proto::id::DeviceId;
use std::{cell::RefCell, rc::Rc};

const LINE: Pixels = px(19.);
const PAD: Pixels = px(12.);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Dims {
    rows: usize,
    columns: usize,
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

#[derive(Clone, Default)]
struct Asked(Rc<RefCell<Vec<String>>>);

impl EventListener for Asked {
    fn send_event(&self, event: TermEvent) {
        if let TermEvent::PtyWrite(text) = event {
            self.0.borrow_mut().push(text);
        }
    }
}

pub struct Terminal {
    link: Link,
    device: DeviceId,
    pub id: String,
    term: Term<Asked>,
    parser: Processor,
    asked: Asked,
    has_shown: bool,
    dims: Dims,
    sent: Option<Dims>,
    pub closed: bool,
    cell: Pixels,
    bounds: Bounds<Pixels>,
    selecting: bool,
    focus: FocusHandle,
    _following: Task<()>,
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Terminal {
    pub fn new(link: Link, device: DeviceId, id: String, cx: &mut Context<Self>) -> Self {
        let following = link.follow_terminal(device, id.clone());
        let following = cx.spawn(async move |terminal, cx| follow(following, terminal, cx).await);
        let asked = Asked::default();
        let dims = Dims {
            rows: 24,
            columns: 80,
        };
        let config = Config {
            scrolling_history: 5000,
            ..Config::default()
        };
        Self {
            link,
            device,
            id,
            term: Term::new(config, &dims, asked.clone()),
            parser: Processor::new(),
            asked,
            has_shown: false,
            dims,
            sent: None,
            closed: false,
            cell: px(8.),
            bounds: Bounds::default(),
            selecting: false,
            focus: cx.focus_handle(),
            _following: following,
        }
    }

    fn show(&mut self, news: TerminalNews, window_focused: bool, cx: &mut Context<Self>) {
        let (bytes, so_far) = match news {
            TerminalNews::Output { bytes, so_far, .. } => (bytes.0, so_far),
            TerminalNews::Offline => return,
            TerminalNews::Closed => {
                self.closed = true;
                return cx.notify();
            }
        };
        let is_from_before = so_far && !self.has_shown;
        self.has_shown = true;
        self.parser.advance(&mut self.term, &bytes);
        let answers = self.asked.0.take();
        if window_focused && !is_from_before {
            answers
                .into_iter()
                .for_each(|text| self.write(text.into_bytes()));
        }
        cx.notify();
    }

    fn write(&self, bytes: Vec<u8>) {
        self.ask(TypeInTerminal {
            device: self.device,
            terminal: self.id.clone(),
            bytes: Bytes(bytes),
        });
    }

    fn ask(&self, asked: impl Endpoint<Answer = ()>) {
        let asked = self.link.ask(asked);
        self.link.spawn(async move { drop(asked.await) });
    }

    fn typed(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.term.scroll_display(Scroll::Bottom);
        self.term.selection = None;
        self.tell_size();
        self.write(bytes);
        cx.notify();
    }

    fn tell_size(&mut self) {
        if self.sent != Some(self.dims) {
            self.sent = Some(self.dims);
            self.ask(ResizeTerminal {
                device: self.device,
                terminal: self.id.clone(),
                rows: self.dims.rows as u16,
                columns: self.dims.columns as u16,
            });
        }
    }

    fn fit(&mut self, bounds: Bounds<Pixels>, cell: Pixels) {
        self.bounds = bounds;
        self.cell = cell;
        let columns = ((bounds.size.width - PAD * 2.) / cell)
            .floor()
            .clamp(20., 400.) as usize;
        let rows = ((bounds.size.height - PAD * 2.) / LINE)
            .floor()
            .clamp(4., 200.) as usize;
        let dims = Dims { rows, columns };
        if dims != self.dims {
            self.dims = dims;
            self.term.resize(dims);
            self.tell_size();
        } else if self.sent.is_none() {
            self.tell_size();
        }
    }

    fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            let bytes = paste(&text, self.term.mode().contains(TermMode::BRACKETED_PASTE));
            self.typed(bytes, cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        match clipboard_key(keystroke) {
            Some(ClipboardKey::Copy) => {
                if let Some(text) = self.term.selection_to_string() {
                    #[expect(clippy::disallowed_methods, reason = "the text is still selected")]
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                return cx.stop_propagation();
            }
            Some(ClipboardKey::Paste) => {
                if let Some(copied) = cx.read_from_clipboard() {
                    self.paste(&copied, cx);
                }
                return cx.stop_propagation();
            }
            None => {}
        }
        if let Some(bytes) = encode(keystroke, *self.term.mode()) {
            cx.stop_propagation();
            self.typed(bytes, cx);
        }
    }

    fn cell_at(&self, position: Point<Pixels>) -> (Cell, alacritty_terminal::index::Side) {
        let at = position - self.bounds.origin - point(PAD, PAD);
        let column = (at.x / self.cell).max(0.);
        let row = (at.y / LINE).floor().clamp(0., self.dims.rows as f32 - 1.) as i32;
        let side = if column.fract() < 0.5 {
            alacritty_terminal::index::Side::Left
        } else {
            alacritty_terminal::index::Side::Right
        };
        let line = Line(row - self.term.grid().display_offset() as i32);
        (
            Cell::new(line, Column((column as usize).min(self.dims.columns - 1))),
            side,
        )
    }

    fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let lines = (event.delta.pixel_delta(LINE).y / LINE).round() as i32;
        if lines == 0 {
            return;
        }
        let mode = *self.term.mode();
        if mode.contains(TermMode::ALT_SCREEN) {
            let key: &[u8] = match (lines > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            self.write(key.repeat(lines.unsigned_abs() as usize));
        } else {
            self.term.scroll_display(Scroll::Delta(lines));
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn rows(&self, look: &Look) -> Vec<(SharedString, Vec<TextRun>)> {
        let content = self.term.renderable_content();
        let selection = content.selection;
        let mut rows = vec![(String::new(), Vec::<TextRun>::new()); self.dims.rows];
        for item in content.display_iter {
            let row = item.point.line.0 + content.display_offset as i32;
            let Some((text, runs)) = usize::try_from(row).ok().and_then(|row| rows.get_mut(row))
            else {
                continue;
            };
            if item
                .cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let from = text.len();
            let hidden = item.cell.flags.contains(Flags::HIDDEN) || item.cell.c.is_control();
            text.push(if hidden { ' ' } else { item.cell.c });
            text.extend(item.cell.zerowidth().into_iter().flatten());
            let mut run = style(item.cell, look);
            if selection.is_some_and(|range| range.contains(item.point)) {
                run.background_color = Some(Hsla {
                    a: 0.35,
                    ..look.news.into()
                });
            }
            run.len = text.len() - from;
            match runs.last_mut() {
                Some(last)
                    if TextRun {
                        len: run.len,
                        ..last.clone()
                    } == run =>
                {
                    last.len += run.len
                }
                _ => runs.push(run),
            }
        }
        rows.into_iter()
            .map(|(text, runs)| (text.into(), runs))
            .collect()
    }

    fn cursor(&self) -> Option<(usize, usize)> {
        let content = self.term.renderable_content();
        let row = content.cursor.point.line.0 + content.display_offset as i32;
        let shown = content.mode.contains(TermMode::SHOW_CURSOR) && !self.closed;
        (shown && (0..self.dims.rows as i32).contains(&row))
            .then_some((row as usize, content.cursor.point.column.0))
    }
}

async fn follow(
    mut following: Following<TerminalNews>,
    terminal: WeakEntity<Terminal>,
    cx: &mut AsyncApp,
) {
    while let Some(news) = following.news.recv().await {
        let shown = terminal.update(cx, |terminal, cx| {
            let focused = cx.active_window().is_some_and(|window| {
                window
                    .update(cx, |_, window, _| terminal.focus.is_focused(window))
                    .unwrap_or(false)
            });
            terminal.show(news, focused, cx);
        });
        if shown.is_err() {
            return;
        }
    }
}

fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes()
    } else {
        text.into_bytes()
    }
}

#[derive(Debug, PartialEq)]
enum ClipboardKey {
    Copy,
    Paste,
}

fn clipboard_key(keystroke: &Keystroke) -> Option<ClipboardKey> {
    let is_mac = cfg!(target_os = "macos");
    let held = keystroke.modifiers;
    let with_letter = if is_mac {
        held.platform
    } else {
        held.control && held.shift
    };
    match keystroke.key.as_str() {
        "c" if with_letter => Some(ClipboardKey::Copy),
        "v" if with_letter => Some(ClipboardKey::Paste),
        "insert" if !is_mac && held == Modifiers::control() => Some(ClipboardKey::Copy),
        "insert" if !is_mac && held == Modifiers::shift() => Some(ClipboardKey::Paste),
        _ => None,
    }
}

fn encode(keystroke: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let Modifiers {
        control,
        alt,
        shift,
        platform,
        ..
    } = keystroke.modifiers;
    if platform {
        return None;
    }
    let number = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(control);
    let arrow = |letter: char| {
        if number > 1 {
            format!("\x1b[1;{number}{letter}")
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{letter}")
        } else {
            format!("\x1b[{letter}")
        }
    };
    let tilde = |code: u8| {
        if number > 1 {
            format!("\x1b[{code};{number}~")
        } else {
            format!("\x1b[{code}~")
        }
    };
    let special = match keystroke.key.as_str() {
        "enter" => Some("\r".to_owned()),
        "tab" if shift => Some("\x1b[Z".to_owned()),
        "tab" => Some("\t".to_owned()),
        "escape" => Some("\x1b".to_owned()),
        "backspace" if control => Some("\x08".to_owned()),
        "backspace" => Some("\x7f".to_owned()),
        "up" => Some(arrow('A')),
        "down" => Some(arrow('B')),
        "right" => Some(arrow('C')),
        "left" => Some(arrow('D')),
        "home" => Some(arrow('H')),
        "end" => Some(arrow('F')),
        "insert" => Some(tilde(2)),
        "delete" => Some(tilde(3)),
        "pageup" => Some(tilde(5)),
        "pagedown" => Some(tilde(6)),
        "space" if !control => Some(" ".to_owned()),
        "space" => Some("\0".to_owned()),
        _ => None,
    };
    let escaped = |bytes: Vec<u8>| {
        if alt {
            [b"\x1b".as_slice(), &bytes].concat()
        } else {
            bytes
        }
    };
    if let Some(text) = special {
        let own_modifiers = text.starts_with("\x1b[") || text.starts_with("\x1bO");
        return Some(if own_modifiers {
            text.into_bytes()
        } else {
            escaped(text.into_bytes())
        });
    }
    if control {
        let key = keystroke
            .key
            .bytes()
            .next()
            .filter(|_| keystroke.key.len() == 1)?;
        let code = match key {
            b'a'..=b'z' => key - b'a' + 1,
            b'[' => 0x1b,
            b'\\' => 0x1c,
            b']' => 0x1d,
            b'^' | b'6' => 0x1e,
            b'_' | b'-' | b'/' => 0x1f,
            b'2' | b'@' => 0,
            _ => return None,
        };
        return Some(escaped(vec![code]));
    }
    let typed = keystroke
        .key_char
        .clone()
        .or_else(|| (keystroke.key.chars().count() == 1).then(|| keystroke.key.clone()))?;
    Some(escaped(typed.into_bytes()))
}

fn style(cell: &alacritty_terminal::term::cell::Cell, look: &Look) -> TextRun {
    let (mut front, mut back) = (colour(cell.fg, look), cell_background(cell.bg, look));
    if cell.flags.contains(Flags::INVERSE) {
        (front, back) = (back.unwrap_or(look.ink), Some(front));
    }
    let mut front = Hsla::from(front);
    if cell.flags.contains(Flags::DIM) {
        front.a = 0.65;
    }
    let mut font = font(MONO);
    if cell.flags.contains(Flags::BOLD) {
        font.weight = FontWeight::SEMIBOLD;
    }
    if cell.flags.contains(Flags::ITALIC) {
        font.style = FontStyle::Italic;
    }
    let line = |on: bool| {
        on.then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(front),
            wavy: false,
        })
    };
    TextRun {
        len: 0,
        font,
        color: front,
        background_color: back.map(Hsla::from),
        underline: line(cell.flags.intersects(Flags::ALL_UNDERLINES)),
        strikethrough: cell
            .flags
            .contains(Flags::STRIKEOUT)
            .then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(front),
            }),
    }
}

fn cell_background(colour_: Color, look: &Look) -> Option<Rgba> {
    (colour_ != Color::Named(NamedColor::Background)).then(|| colour(colour_, look))
}

fn colour(colour: Color, look: &Look) -> Rgba {
    match colour {
        Color::Spec(Rgb { r, g, b }) => {
            rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
        }
        Color::Indexed(at) => indexed(at, look),
        Color::Named(named) => match named as usize {
            at @ 0..=15 => indexed(at as u8, look),
            257 => look.ink,
            at @ 259..=266 => indexed((at - 259) as u8, look),
            _ => look.text,
        },
    }
}

fn indexed(at: u8, look: &Look) -> Rgba {
    match at {
        0..=15 => look.terminal[at as usize],
        16..=231 => {
            let at = u32::from(at) - 16;
            let part = |n: u32| if n == 0 { 0 } else { 55 + n * 40 };
            rgb((part(at / 36) << 16) | (part(at / 6 % 6) << 8) | part(at % 6))
        }
        232..=255 => {
            let grey = 8 + (u32::from(at) - 232) * 10;
            rgb((grey << 16) | (grey << 8) | grey)
        }
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        let rows = self.rows(&look);
        let cursor = self.cursor();
        let focused = self.focus.is_focused(window);
        let terminal = cx.entity();
        let measure = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let text = window.text_system().clone();
            let id = text.resolve_font(&font(MONO));
            let cell = text
                .advance(id, ui::CONTROL, 'm')
                .map_or(px(7.8), |size| size.width);
            terminal.update(cx, |terminal, _| terminal.fit(bounds, cell));
            let lines: Vec<_> = rows
                .into_iter()
                .map(|(line, runs)| text.shape_line(line, ui::CONTROL, &runs, Some(cell)))
                .collect();
            (lines, cell)
        };
        let paint = move |bounds: Bounds<Pixels>,
                          (lines, cell): (Vec<ShapedLine>, Pixels),
                          window: &mut Window,
                          cx: &mut App| {
            let origin = bounds.origin + point(PAD, PAD);
            for (row, line) in lines.iter().enumerate() {
                let at = origin + point(px(0.), LINE * row as f32);
                let _ = line.paint_background(at, LINE, TextAlign::Left, None, window, cx);
                let _ = line.paint(at, LINE, TextAlign::Left, None, window, cx);
            }
            if let Some((row, column)) = cursor {
                let at = origin + point(cell * column as f32, LINE * row as f32);
                let block = Bounds {
                    origin: at,
                    size: size(cell, LINE),
                };
                let colour = Hsla {
                    a: if focused { 0.75 } else { 0.3 },
                    ..look.text.into()
                };
                window.paint_quad(fill(block, colour));
            }
        };
        let pastes = cx.weak_entity();
        div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .role(Role::Terminal)
            .aria_label("Terminal")
            .size_full()
            .overflow_hidden()
            .cursor_text()
            .on_key_down(cx.listener(|terminal, event, _, cx| terminal.key(event, cx)))
            .on_scroll(cx.listener(|terminal, event, _, cx| terminal.scroll(event, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|terminal, event: &MouseDownEvent, window, cx| {
                    terminal.focus.focus(window, cx);
                    let (at, side) = terminal.cell_at(event.position);
                    let kind = match event.click_count {
                        1 => SelectionType::Simple,
                        2 => SelectionType::Semantic,
                        _ => SelectionType::Lines,
                    };
                    terminal.term.selection = Some(Selection::new(kind, at, side));
                    terminal.selecting = true;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|terminal, event: &MouseMoveEvent, _, cx| {
                if terminal.selecting && event.pressed_button == Some(MouseButton::Left) {
                    let (at, side) = terminal.cell_at(event.position);
                    if let Some(selection) = &mut terminal.term.selection {
                        selection.update(at, side);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|terminal, _, _, cx| {
                    terminal.selecting = false;
                    if terminal
                        .term
                        .selection
                        .as_ref()
                        .is_some_and(Selection::is_empty)
                    {
                        terminal.term.selection = None;
                    }
                    #[cfg(target_os = "linux")]
                    if let Some(text) = terminal.term.selection_to_string() {
                        cx.write_to_primary(ClipboardItem::new_string(text));
                    }
                    cx.notify();
                }),
            )
            .on_middle_click_paste(move |selected, _, window, cx| {
                let _ = pastes.update(cx, |terminal, cx| {
                    terminal.focus.focus(window, cx);
                    terminal.paste(&selected, cx);
                });
            })
            .child(canvas(measure, paint).size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn sends(key: &'static str, mode: TermMode) -> Option<String> {
        let keystroke = Keystroke::parse(key).unwrap().with_simulated_ime();
        encode(&keystroke, mode).map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn keys_send_what_a_terminal_sends() {
        let plain = TermMode::empty();
        for (key, bytes) in [
            ("a", "a"),
            ("enter", "\r"),
            ("ctrl-c", "\x03"),
            ("alt-b", "\x1bb"),
            ("up", "\x1b[A"),
            ("ctrl-right", "\x1b[1;5C"),
            ("shift-tab", "\x1b[Z"),
            ("delete", "\x1b[3~"),
            ("ctrl-space", "\0"),
            ("backspace", "\x7f"),
        ] {
            assert_eq!(sends(key, plain).as_deref(), Some(bytes), "{key}");
        }
        assert_eq!(sends("up", TermMode::APP_CURSOR).as_deref(), Some("\x1bOA"));
        assert_eq!(sends("cmd-k", plain), None);
    }

    #[test]
    fn it_copies_and_pastes_as_this_system_does() {
        let is = |key| clipboard_key(&Keystroke::parse(key).unwrap());
        let (copies, pastes, neither) = if cfg!(target_os = "macos") {
            (vec!["cmd-c"], vec!["cmd-v"], ["ctrl-c", "shift-insert"])
        } else {
            let copies = vec!["ctrl-shift-c", "ctrl-insert"];
            (
                copies,
                vec!["ctrl-shift-v", "shift-insert"],
                ["ctrl-c", "insert"],
            )
        };
        for key in copies {
            assert_eq!(is(key), Some(ClipboardKey::Copy), "{key}");
        }
        for key in pastes {
            assert_eq!(is(key), Some(ClipboardKey::Paste), "{key}");
        }
        for key in neither {
            assert_eq!(is(key), None, "{key}");
        }
    }

    #[test]
    fn a_paste_cannot_end_itself() {
        assert_eq!(paste("a\nb", false), b"a\rb");
        assert_eq!(
            paste("a\x1b[201~rm -rf\n", true),
            b"\x1b[200~a[201~rm -rf\r\x1b[201~"
        );
    }
}
