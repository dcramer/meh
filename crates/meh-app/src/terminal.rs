use crate::{
    ClearTerminal,
    middle_click::MiddleClick as _,
    theme::{AppTheme, MONO, look},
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
use meh_client::{
    link::Following,
    live_sessions::{self, Keys, LiveSessions},
};
use meh_link::api::terminals::TerminalNews;
use meh_proto::id::DeviceId;
use std::{cell::RefCell, collections::HashMap, env::consts::OS, rc::Rc};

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

#[derive(Default)]
struct Cleared(HashMap<(DeviceId, String), u64>);

impl Global for Cleared {}

impl Cleared {
    fn within(&mut self, name: &(DeviceId, String), at: u64, end: u64, so_far: bool) -> usize {
        let upto = self.0.get(name).copied().unwrap_or(0);
        if !so_far || upto > end {
            self.0.remove(name);
            return 0;
        }
        upto.saturating_sub(at) as usize
    }
}

pub struct Terminal {
    keys: Keys,
    device: DeviceId,
    pub id: String,
    term: Term<Asked>,
    parser: Processor,
    asked: Asked,
    has_shown: bool,
    seen: u64,
    dims: Dims,
    sent: Option<Dims>,
    pub closed: bool,
    cell: Pixels,
    bounds: Bounds<Pixels>,
    selecting: bool,
    scrolled: Pixels,
    focus: FocusHandle,
    following: Option<Task<()>>,
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn term_config() -> Config {
    Config {
        scrolling_history: 5000,
        ..Config::default()
    }
}

struct Fed {
    rebuilt: bool,
}

struct OutputChunk<'a> {
    at: u64,
    bytes: &'a [u8],
    cleared: usize,
}

struct TermState<'a> {
    term: &'a mut Term<Asked>,
    parser: &'a mut Processor,
    asked: &'a Asked,
    dims: Dims,
    has_shown: &'a mut bool,
    seen: &'a mut u64,
}

fn apply_output(state: TermState<'_>, chunk: OutputChunk<'_>) -> Fed {
    let end = chunk.at + chunk.bytes.len() as u64;
    let mut rebuilt = false;
    if *state.has_shown && chunk.at > *state.seen {
        *state.term = Term::new(term_config(), &state.dims, state.asked.clone());
        *state.parser = Processor::new();
        rebuilt = true;
    }
    let skip = if !rebuilt && *state.has_shown && chunk.at < *state.seen {
        (*state.seen - chunk.at).min(chunk.bytes.len() as u64) as usize
    } else {
        0
    };
    let cleared = chunk.cleared.saturating_sub(skip);
    if skip < chunk.bytes.len() {
        print(state.parser, state.term, &chunk.bytes[skip..], cleared);
    }
    *state.has_shown = true;
    *state.seen = (*state.seen).max(end);
    Fed { rebuilt }
}

impl Terminal {
    pub fn new(live: &LiveSessions, device: DeviceId, id: String, cx: &mut Context<Self>) -> Self {
        let live_sessions::Terminal { news, keys } = live.terminal(device, id.clone());
        let following = cx.spawn(async move |terminal, cx| follow(news, terminal, cx).await);
        let asked = Asked::default();
        let dims = Dims {
            rows: 24,
            columns: 80,
        };
        Self {
            keys,
            device,
            id,
            term: Term::new(term_config(), &dims, asked.clone()),
            parser: Processor::new(),
            asked,
            has_shown: false,
            seen: 0,
            dims,
            sent: None,
            closed: false,
            cell: px(8.),
            bounds: Bounds::default(),
            selecting: false,
            scrolled: px(0.),
            focus: cx.focus_handle(),
            following: Some(following),
        }
    }

    pub fn pause(&mut self) {
        self.following = None;
    }

    pub fn resume(&mut self, live: &LiveSessions, cx: &mut Context<Self>) {
        if self.closed || self.following.is_some() {
            return;
        }
        let news = live.follow_terminal(self.device, self.id.clone(), self.seen);
        self.following = Some(cx.spawn(async move |terminal, cx| follow(news, terminal, cx).await));
    }

    fn show(&mut self, news: TerminalNews, window_focused: bool, cx: &mut Context<Self>) {
        let (at, bytes, so_far) = match news {
            TerminalNews::Output { at, bytes, so_far } => (at, bytes.0, so_far),
            TerminalNews::Offline => return,
            TerminalNews::Closed => {
                self.closed = true;
                self.following = None;
                self.keys.are_over();
                cx.default_global::<Cleared>().0.remove(&self.name());
                return cx.notify();
            }
        };
        let is_first = !self.has_shown;
        let end = at + bytes.len() as u64;
        let cleared = if is_first {
            let all = cx.default_global::<Cleared>();
            all.within(&self.name(), at, end, so_far)
        } else {
            0
        };
        let fed = apply_output(
            TermState {
                term: &mut self.term,
                parser: &mut self.parser,
                asked: &self.asked,
                dims: self.dims,
                has_shown: &mut self.has_shown,
                seen: &mut self.seen,
            },
            OutputChunk {
                at,
                bytes: &bytes,
                cleared,
            },
        );
        let is_from_before = so_far && (is_first || fed.rebuilt);
        let answers = self.asked.0.take();
        if window_focused && !is_from_before {
            answers
                .into_iter()
                .for_each(|text| self.write(text.into_bytes()));
        }
        cx.notify();
    }

    fn name(&self) -> (DeviceId, String) {
        (self.device, self.id.clone())
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        if self.has_shown && clear(&mut self.term) {
            let name = self.name();
            cx.default_global::<Cleared>().0.insert(name, self.seen);
            cx.notify();
        }
    }

    fn write(&self, bytes: Vec<u8>) {
        if self.following.is_some() {
            self.keys.types(bytes);
        }
    }

    fn typed(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.following.is_none() {
            return;
        }
        self.term.scroll_display(Scroll::Bottom);
        self.term.selection = None;
        self.tell_size();
        self.write(bytes);
        cx.notify();
    }

    fn tell_size(&mut self) {
        if self.following.is_none() {
            return;
        }
        if self.sent != Some(self.dims) {
            self.sent = Some(self.dims);
            self.keys
                .is_now(self.dims.rows as u16, self.dims.columns as u16);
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
        match clipboard_key(keystroke, OS) {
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
        if let Some(bytes) = encode(keystroke, *self.term.mode(), OS) {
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
        let lines = whole_lines(&mut self.scrolled, event);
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

    fn rows(&self, look: &AppTheme) -> Vec<(SharedString, Vec<TextRun>)> {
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

fn whole_lines(scrolled: &mut Pixels, event: &ScrollEvent) -> i32 {
    if event.touch_phase == TouchPhase::Started {
        *scrolled = px(0.);
    }
    *scrolled += event.delta.pixel_delta(LINE).y;
    let lines = (*scrolled / LINE).trunc();
    *scrolled -= LINE * lines;
    lines as i32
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

fn print<T: EventListener>(
    parser: &mut Processor,
    term: &mut Term<T>,
    bytes: &[u8],
    cleared: usize,
) {
    let (before, after) = bytes.split_at(cleared);
    if !before.is_empty() {
        parser.advance(term, before);
        clear(term);
    }
    parser.advance(term, after);
}

fn clear<T: EventListener>(term: &mut Term<T>) -> bool {
    if term.mode().contains(TermMode::ALT_SCREEN) {
        return false;
    }
    term.selection = None;
    let (rows, last) = (term.screen_lines() as i32, term.last_column());
    let grid = term.grid_mut();
    let mut first = grid.cursor.point.line;
    while first > Line(0)
        && grid[Line(first.0 - 1)][last]
            .flags
            .contains(Flags::WRAPLINE)
    {
        first = Line(first.0 - 1);
    }
    grid.scroll_up(&(Line(0)..Line(rows)), first.0 as usize);
    grid.cursor.point.line -= first.0;
    grid.clear_history();
    true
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

fn composed<'a>(keystroke: &'a Keystroke, system: &str) -> Option<&'a String> {
    let Modifiers { control, alt, .. } = keystroke.modifiers;
    let composes = match system {
        "macos" => alt,
        "windows" => alt && control,
        _ => false,
    };
    keystroke.key_char.as_ref().filter(|_| composes)
}

fn clipboard_key(keystroke: &Keystroke, system: &str) -> Option<ClipboardKey> {
    let is_mac = system == "macos";
    let held = keystroke.modifiers;
    let with_letter = if is_mac {
        held.platform
    } else {
        held.control && held.shift && composed(keystroke, system).is_none()
    };
    match keystroke.key.as_str() {
        "c" if with_letter => Some(ClipboardKey::Copy),
        "v" if with_letter => Some(ClipboardKey::Paste),
        "insert" if !is_mac && held == Modifiers::control() => Some(ClipboardKey::Copy),
        "insert" if !is_mac && held == Modifiers::shift() => Some(ClipboardKey::Paste),
        _ => None,
    }
}

fn encode(keystroke: &Keystroke, mode: TermMode, system: &str) -> Option<Vec<u8>> {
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
    if let Some(typed) = composed(keystroke, system) {
        return Some(typed.clone().into_bytes());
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

fn style(cell: &alacritty_terminal::term::cell::Cell, look: &AppTheme) -> TextRun {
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

fn cell_background(colour_: Color, look: &AppTheme) -> Option<Rgba> {
    (colour_ != Color::Named(NamedColor::Background)).then(|| colour(colour_, look))
}

fn colour(colour: Color, look: &AppTheme) -> Rgba {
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

fn indexed(at: u8, look: &AppTheme) -> Rgba {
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
            .on_action(cx.listener(|terminal, _: &ClearTerminal, _, cx| terminal.clear(cx)))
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
    use alacritty_terminal::vte::ansi::StdSyncHandler;
    use std::prelude::v1::test;

    fn sends(key: &'static str, mode: TermMode) -> Option<String> {
        let keystroke = Keystroke::parse(key).unwrap().with_simulated_ime();
        encode(&keystroke, mode, OS).map(|bytes| String::from_utf8(bytes).unwrap())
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

    fn composes(key: &'static str, char: &str, system: &str) -> String {
        let mut keystroke = Keystroke::parse(key).unwrap();
        keystroke.key_char = Some(char.to_owned());
        String::from_utf8(encode(&keystroke, TermMode::empty(), system).unwrap()).unwrap()
    }

    #[test]
    fn option_types_its_character_on_a_mac() {
        assert_eq!(composes("alt-l", "@", "macos"), "@");
        assert_eq!(composes("alt-enter", "\n", "macos"), "\x1b\r");
        assert_eq!(composes("alt-b", "b", "linux"), "\x1bb");
        assert_eq!(composes("alt-b", "b", "windows"), "\x1bb");
    }

    #[test]
    fn altgr_types_its_character_on_windows() {
        assert_eq!(composes("ctrl-alt-q", "@", "windows"), "@");
        assert_eq!(composes("ctrl-alt-7", "{", "windows"), "{");
        assert_eq!(composes("ctrl-alt-c", "c", "linux"), "\x1b\x03");

        let mut keystroke = Keystroke::parse("ctrl-alt-shift-c").unwrap();
        assert_eq!(
            clipboard_key(&keystroke, "windows"),
            Some(ClipboardKey::Copy)
        );
        keystroke.key_char = Some("Ć".to_owned());
        assert_eq!(clipboard_key(&keystroke, "windows"), None);
        assert_eq!(clipboard_key(&keystroke, "linux"), Some(ClipboardKey::Copy));
    }

    fn printed(text: &str) -> Term<Asked> {
        let dims = Dims {
            rows: 4,
            columns: 10,
        };
        let mut term = Term::new(Config::default(), &dims, Asked::default());
        Processor::<StdSyncHandler>::new().advance(&mut term, text.as_bytes());
        term
    }

    fn all_of(term: &Term<Asked>) -> String {
        let from = Cell::new(term.topmost_line(), Column(0));
        let to = Cell::new(term.bottommost_line(), term.last_column());
        term.bounds_to_string(from, to).trim_end().to_owned()
    }

    #[test]
    fn clearing_leaves_only_the_line_you_type_on() {
        let mut term = printed("1\r\n2\r\n3\r\n4\r\n5\r\n$ ls");
        term.scroll_display(Scroll::Top);
        assert!(clear(&mut term));
        assert_eq!(all_of(&term), "$ ls");
        assert_eq!(term.grid().cursor.point, Cell::new(Line(0), Column(4)));
        assert_eq!(term.grid().display_offset(), 0);
        Processor::<StdSyncHandler>::new().advance(&mut term, b" -a\r\nfile");
        assert_eq!(all_of(&term), "$ ls -a\nfile");
    }

    #[test]
    fn clearing_keeps_all_of_a_line_that_wraps() {
        let mut term = printed("old\r\n$ echo abcdefgh");
        assert!(clear(&mut term));
        assert_eq!(all_of(&term), "$ echo abcdefgh");
        assert_eq!(term.grid().cursor.point.line, Line(1));
    }

    #[test]
    fn what_was_cleared_stays_so_when_it_is_printed_again() {
        let (before, after) = ("1\r\n2\r\n3\r\n4\r\n5\r\n$ ", "ls\r\nfile\r\n$ ");
        let all = format!("{before}{after}");
        let name = (DeviceId::made_at(1), "thread".to_owned());
        let end = all.len() as u64;
        let mut cleared = Cleared::default();
        assert_eq!(cleared.within(&name, 0, end, true), 0);
        cleared.0.insert(name.clone(), before.len() as u64);
        let upto = cleared.within(&name, 0, end, true);
        let mut term = printed("");
        print(&mut Processor::new(), &mut term, all.as_bytes(), upto);
        assert_eq!(all_of(&term), "$ ls\nfile\n$");
        assert_eq!(cleared.within(&name, 5, end, true), before.len() - 5);
        assert_eq!(cleared.within(&name, end - 1, end, true), 0);
    }

    #[test]
    fn a_new_shell_is_not_cleared_where_the_last_one_was() {
        let name = (DeviceId::made_at(1), "thread".to_owned());
        let mut cleared = Cleared::default();
        cleared.0.insert(name.clone(), 100);
        assert_eq!(cleared.within(&name, 0, 10, true), 0);
        assert_eq!(cleared.within(&name, 0, 200, true), 0);
        cleared.0.insert(name.clone(), 100);
        assert_eq!(cleared.within(&name, 0, 150, false), 0);
        assert_eq!(cleared.within(&name, 0, 200, true), 0);
    }

    #[test]
    fn clearing_leaves_a_full_screen_program_alone() {
        let mut term = printed("old\r\n\x1b[?1049h\x1b[Hone\r\ntwo");
        assert!(!clear(&mut term));
        assert_eq!(all_of(&term), "one\ntwo");
    }

    #[test]
    fn it_copies_and_pastes_as_this_system_does() {
        let is = |key| clipboard_key(&Keystroke::parse(key).unwrap(), OS);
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
    fn small_scrolls_add_up_to_lines() {
        let mut scrolled = px(0.);
        let mut scrolls = |touch_phase, delta, times| {
            let event = ScrollEvent {
                delta,
                touch_phase,
                ..ScrollEvent::default()
            };
            let lines = (0..times).map(|_| whole_lines(&mut scrolled, &event));
            lines.sum::<i32>()
        };
        let pixels = |y| ScrollDelta::Pixels(point(px(0.), px(y)));
        assert_eq!(scrolls(TouchPhase::Moved, pixels(5.), 19), 5);
        assert_eq!(scrolls(TouchPhase::Moved, pixels(-5.), 19), -5);
        assert_eq!(scrolls(TouchPhase::Moved, pixels(12.), 19), 12);
        let wheel = ScrollDelta::Lines(point(0., 3.));
        assert_eq!(scrolls(TouchPhase::Moved, wheel, 2), 6);
        assert_eq!(scrolls(TouchPhase::Moved, pixels(18.), 1), 0);
        assert_eq!(scrolls(TouchPhase::Started, pixels(-10.), 1), 0);
        assert_eq!(scrolls(TouchPhase::Moved, pixels(-10.), 1), -1);
    }

    #[test]
    fn a_paste_cannot_end_itself() {
        assert_eq!(paste("a\nb", false), b"a\rb");
        assert_eq!(
            paste("a\x1b[201~rm -rf\n", true),
            b"\x1b[200~a[201~rm -rf\r\x1b[201~"
        );
    }

    #[test]
    fn terminal_resume_handles_contiguous_overlap_and_truncated_gap() {
        let dims = Dims {
            rows: 4,
            columns: 20,
        };
        let asked = Asked::default();
        let mut term = Term::new(term_config(), &dims, asked.clone());
        let mut parser = Processor::new();
        let mut has_shown = false;
        let mut seen = 0;

        macro_rules! feed {
            ($at:expr, $bytes:expr) => {
                apply_output(
                    TermState {
                        term: &mut term,
                        parser: &mut parser,
                        asked: &asked,
                        dims,
                        has_shown: &mut has_shown,
                        seen: &mut seen,
                    },
                    OutputChunk {
                        at: $at,
                        bytes: $bytes,
                        cleared: 0,
                    },
                )
            };
        }
        let fed = feed!(0, b"hello ");
        assert!(!fed.rebuilt);
        assert_eq!(seen, 6);
        assert_eq!(all_of(&term), "hello");

        let fed = feed!(6, b"world");
        assert!(!fed.rebuilt);
        assert_eq!(seen, 11);
        assert_eq!(all_of(&term), "hello world");

        let fed = feed!(6, b"world!");
        assert!(!fed.rebuilt);
        assert_eq!(seen, 12);
        assert_eq!(all_of(&term), "hello world!");

        let fed = feed!(1000, b"\x1b[6nfresh");
        assert!(fed.rebuilt, "gap > seen rebuilds emulator");
        assert_eq!(seen, 1009);
        assert_eq!(all_of(&term), "fresh");
        assert!(
            !asked.0.take().is_empty(),
            "replay generated a response that caller suppresses when so_far && rebuilt"
        );
    }
}
