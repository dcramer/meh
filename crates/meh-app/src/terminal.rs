//! A terminal on another computer. The bytes come from there; the screen they make is
//! worked out here. Every app shows the same one, sized to whoever typed last (GW7).

use crate::look::{Look, MONO, look};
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
    api::{TerminalAction, TerminalChunk, WorkerCommand},
    pairing::Bytes,
};
use meh_proto::id::DeviceId;
use std::{cell::RefCell, rc::Rc};

const TEXT: Pixels = px(13.);
const LINE: Pixels = px(18.);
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

/// What the program asked the terminal itself, such as where the cursor is.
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
    worker: DeviceId,
    pub id: String,
    term: Term<Asked>,
    parser: Processor,
    asked: Asked,
    /// How many bytes have been shown. Earlier ones are repeats.
    at: u64,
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
    pub fn new(link: Link, worker: DeviceId, id: String, cx: &mut Context<Self>) -> Self {
        let following = link.follow_terminal(worker, id.clone());
        let read = WorkerCommand::Terminal {
            terminal: id.clone(),
            action: TerminalAction::Read,
        };
        let replay = link.ask_worker::<TerminalChunk>(worker, read);
        let following =
            cx.spawn(async move |terminal, cx| follow(following, replay, terminal, cx).await);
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
            worker,
            id,
            term: Term::new(config, &dims, asked.clone()),
            parser: Processor::new(),
            asked,
            at: 0,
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

    fn show(
        &mut self,
        chunk: TerminalChunk,
        live: bool,
        window_focused: bool,
        cx: &mut Context<Self>,
    ) {
        if chunk.bytes.0.is_empty() && live {
            self.closed = true;
            return cx.notify();
        }
        let end = chunk.at + chunk.bytes.0.len() as u64;
        // The stream was opened before the replay, so the two overlap.
        let skip = self.at.saturating_sub(chunk.at).min(end - chunk.at) as usize;
        self.parser.advance(&mut self.term, &chunk.bytes.0[skip..]);
        self.at = self.at.max(end);
        // Old questions were answered long ago, and only one app should answer new ones.
        let answers = self.asked.0.take();
        if live && window_focused {
            answers
                .into_iter()
                .for_each(|text| self.write(text.into_bytes()));
        }
        cx.notify();
    }

    fn write(&self, bytes: Vec<u8>) {
        self.act(TerminalAction::Type {
            bytes: Bytes(bytes),
        });
    }

    fn act(&self, action: TerminalAction) {
        let command = WorkerCommand::Terminal {
            terminal: self.id.clone(),
            action,
        };
        // If it doesn't arrive, nothing shows, which is what a terminal does.
        let asked = self
            .link
            .ask_worker::<serde_json::Value>(self.worker, command);
        self.link.spawn(async move { drop(asked.await) });
    }

    pub fn close(&self) {
        self.act(TerminalAction::Close);
    }

    /// Type a line, for a program that's waiting for one.
    pub fn enter(&self, line: &str) {
        self.write(format!("{line}\r").into_bytes());
    }

    fn typed(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.term.scroll_display(Scroll::Bottom);
        self.term.selection = None;
        // Whoever types decides the size.
        self.tell_size();
        self.write(bytes);
        cx.notify();
    }

    fn tell_size(&mut self) {
        if self.sent != Some(self.dims) {
            self.sent = Some(self.dims);
            self.act(TerminalAction::Resize {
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

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let copy_paste = if cfg!(target_os = "macos") {
            modifiers.platform
        } else {
            modifiers.control && modifiers.shift
        };
        match keystroke.key.as_str() {
            "c" if copy_paste => {
                if let Some(text) = self.term.selection_to_string() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                return cx.stop_propagation();
            }
            "v" if copy_paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let bytes = paste(&text, self.term.mode().contains(TermMode::BRACKETED_PASTE));
                    self.typed(bytes, cx);
                }
                return cx.stop_propagation();
            }
            _ => {}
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
            // Full-screen programs have no history here, so the wheel is the arrow keys.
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

    /// Each row's text, and what it looks like.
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
            // The second half of a wide character has no text of its own.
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
                    ..look.running.into()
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

    /// What's on screen, with lines that were only wrapped in one piece.
    pub fn text_shown(&self) -> String {
        let mut text = String::new();
        for item in self.term.renderable_content().display_iter {
            text.push(item.cell.c);
            let ends = item.point.column.0 + 1 == self.dims.columns
                && !item.cell.flags.contains(Flags::WRAPLINE);
            if ends {
                text.push('\n');
            }
        }
        text
    }

    fn cursor(&self) -> Option<(usize, usize)> {
        let content = self.term.renderable_content();
        let row = content.cursor.point.line.0 + content.display_offset as i32;
        let shown = content.mode.contains(TermMode::SHOW_CURSOR) && !self.closed;
        (shown && (0..self.dims.rows as i32).contains(&row))
            .then(|| (row as usize, content.cursor.point.column.0))
    }
}

async fn follow(
    mut following: Following<TerminalChunk>,
    replay: meh_client::link::Asked<TerminalChunk>,
    terminal: WeakEntity<Terminal>,
    cx: &mut AsyncApp,
) {
    let shown = match replay.await {
        Ok(chunk) => terminal.update(cx, |terminal, cx| terminal.show(chunk, false, false, cx)),
        Err(_) => terminal.update(cx, |terminal, cx| {
            terminal.closed = true;
            cx.notify();
        }),
    };
    if shown.is_err() {
        return;
    }
    while let Some(chunk) = following.news.recv().await {
        let shown = terminal.update(cx, |terminal, cx| {
            let focused = cx.active_window().is_some_and(|window| {
                window
                    .update(cx, |_, window, _| terminal.focus.is_focused(window))
                    .unwrap_or(false)
            });
            terminal.show(chunk, true, focused, cx);
        });
        if shown.is_err() {
            return;
        }
    }
}

fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        // What's pasted mustn't be able to end the paste early.
        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes()
    } else {
        text.into_bytes()
    }
}

/// What a key sends. None for ones that are meh's, not the terminal's.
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
        // meh's own shortcuts are taken before this, by the window.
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
        (front, back) = (back.unwrap_or(look.deep), Some(front));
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
            257 => look.deep,
            // Dim ones, by the colour they're a dimmer version of.
            at @ 259..=266 => indexed((at - 259) as u8, look),
            _ => look.text,
        },
    }
}

/// The first 16 are ours, so they read on both backgrounds. The rest are fixed.
fn indexed(at: u8, look: &Look) -> Rgba {
    const DARK: [u32; 16] = [
        0x2e3035, 0xef7b62, 0x7fc08a, 0xe0b054, 0x7fb2ee, 0xc79be0, 0x7cc4dc, 0xcfcdc8, 0x85837e,
        0xf59a86, 0x9ad3a4, 0xf0c878, 0xa3c9f5, 0xd9b8ec, 0xa1d9ea, 0xeceae6,
    ];
    const LIGHT: [u32; 16] = [
        0x1b1c1e, 0xc4412a, 0x2f7d3d, 0x8f6200, 0x1c5fa8, 0x8344a6, 0x1b7a99, 0x5e5c57, 0x73716b,
        0xa93522, 0x256a32, 0x755000, 0x164f8d, 0x6d358c, 0x146580, 0x333438,
    ];
    match at {
        0..=15 => rgb(if look.dark { DARK } else { LIGHT }[at as usize]),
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
                .advance(id, TEXT, 'm')
                .map_or(px(7.8), |size| size.width);
            terminal.update(cx, |terminal, _| terminal.fit(bounds, cell));
            let lines: Vec<_> = rows
                .into_iter()
                .map(|(line, runs)| text.shape_line(line, TEXT, &runs, Some(cell)))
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
        div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .role(Role::Terminal)
            .aria_label("Terminal")
            .size_full()
            .overflow_hidden()
            .bg(look.deep)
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
                    cx.notify();
                }),
            )
            .child(canvas(measure, paint).size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // GPUI has one of its own.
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
    fn a_paste_cannot_end_itself() {
        assert_eq!(paste("a\nb", false), b"a\rb");
        assert_eq!(
            paste("a\x1b[201~rm -rf\n", true),
            b"\x1b[200~a[201~rm -rf\r\x1b[201~"
        );
    }
}
