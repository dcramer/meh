use crate::{look::look, names::Named as _, ui};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};
use image::{ExtendedColorType, ImageEncoder as _, RgbaImage, codecs::png::PngEncoder};
use meh_client::{attached, link::Link, tabs::read_url};
use meh_link::api::{
    self, Frame, Held, Input, MouseIs, OnScreen, Picture, screen::FollowScreen, threads::UseScreen,
};
use meh_proto::{content::Block, id::ThreadId};
use meh_screens::viewer::{Viewer, points};
use meh_video::{CantDecode, Decoder};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const LOOKS_IF_ITS_DRAWN: Duration = Duration::from_secs(5);
const SAYS_IT_STARTS_AFTER: Duration = Duration::from_millis(500);
const LINE: Pixels = px(20.);
const DRAGS_FROM: f64 = 4.;

struct Shown {
    image: Arc<RenderImage>,
    size: Size<Pixels>,
}

struct Began {
    at: Point<Pixels>,
    which: MouseButton,
    modifiers: Modifiers,
}

pub struct Pointed(pub Block);

impl EventEmitter<Pointed> for Screen {}

pub struct Screen {
    link: Link,
    pub thread: ThreadId,
    pub by: String,
    pub id: String,
    name: SharedString,
    shown: Option<Shown>,
    bounds: Bounds<Pixels>,
    viewer: Viewer,
    was_drawn: bool,
    pressed: Option<MouseButton>,
    looks: bool,
    began: Option<Began>,
    focus: FocusHandle,
    following: Option<[Task<()>; 2]>,
    takes_video: bool,
    is_slow: bool,
    address: String,
    pub field: Option<Entity<InputState>>,
    _slow: Task<()>,
}

impl Focusable for Screen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn fitted(bounds: Bounds<Pixels>, its: Size<Pixels>) -> Bounds<Pixels> {
    let by = (bounds.size.width / its.width)
        .min(bounds.size.height / its.height)
        .clamp(0., 1.);
    let shown = its.map(|side| side * by);
    let left = (bounds.size.width - shown.width) / 2.;
    Bounds::new(bounds.origin + point(left, px(0.)), shown)
}

fn within(bounds: Bounds<Pixels>, its: Size<Pixels>, at: Point<Pixels>) -> Option<(f32, f32)> {
    let is_there = bounds.contains(&at) && bounds.size.width > px(0.);
    let by = its.width / bounds.size.width.max(px(1.));
    let at = at - bounds.origin;
    is_there.then(|| (at.x.as_f32() * by, at.y.as_f32() * by))
}

fn nearest(bounds: Bounds<Pixels>, at: Point<Pixels>) -> Point<Pixels> {
    let last = bounds.bottom_right() - point(px(1.), px(1.));
    at.max(&bounds.origin).min(&last)
}

fn held(modifiers: Modifiers) -> Held {
    Held {
        alt: modifiers.alt,
        ctrl: modifiers.control,
        meta: modifiers.platform,
        shift: modifiers.shift,
    }
}

fn button(button: MouseButton) -> Option<api::MouseButton> {
    match button {
        MouseButton::Left => Some(api::MouseButton::Left),
        MouseButton::Middle => Some(api::MouseButton::Middle),
        MouseButton::Right => Some(api::MouseButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

fn pressed(keystroke: &Keystroke) -> Input {
    let modifiers = keystroke.modifiers;
    let named = match keystroke.key.as_str() {
        "enter" => Some("Enter"),
        "tab" => Some("Tab"),
        "backspace" => Some("Backspace"),
        "delete" => Some("Delete"),
        "insert" => Some("Insert"),
        "escape" => Some("Escape"),
        "up" => Some("ArrowUp"),
        "down" => Some("ArrowDown"),
        "left" => Some("ArrowLeft"),
        "right" => Some("ArrowRight"),
        "home" => Some("Home"),
        "end" => Some("End"),
        "pageup" => Some("PageUp"),
        "pagedown" => Some("PageDown"),
        "space" => Some(" "),
        _ => None,
    };
    let types = !modifiers.control && !modifiers.platform;
    let typed = match named {
        Some(" ") => Some(" ".to_owned()),
        Some("Enter") => Some("\r".to_owned()),
        Some(_) => None,
        None => keystroke.key_char.clone(),
    };
    let key = named.map(str::to_owned).or_else(|| typed.clone());
    Input::Key {
        key: key.unwrap_or_else(|| keystroke.key.clone()),
        text: typed.filter(|_| types),
        held: held(modifiers),
    }
}

impl Screen {
    pub fn new(
        link: Link,
        thread: ThreadId,
        by: String,
        id: String,
        name: String,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|screen, cx| {
            if let Some(shown) = screen.shown.take() {
                cx.drop_image(shown.image, None);
            }
        })
        .detach();
        Self {
            link,
            thread,
            by,
            id,
            name: name.into(),
            shown: None,
            bounds: Bounds::default(),
            viewer: Viewer::default(),
            was_drawn: true,
            pressed: None,
            looks: false,
            began: None,
            focus: cx.focus_handle(),
            following: None,
            takes_video: meh_video::is_here(),
            is_slow: false,
            address: String::new(),
            field: None,
            _slow: cx.spawn(async move |screen, cx| {
                cx.background_executor().timer(SAYS_IT_STARTS_AFTER).await;
                let _ = screen.update(cx, |screen, cx| {
                    screen.is_slow = true;
                    cx.notify();
                });
            }),
        }
    }

    pub fn press(&mut self, button: String, choice: Option<String>, cx: &mut Context<Self>) {
        self.does(Input::Press { button, choice }, cx);
    }

    pub fn has_picture(&self) -> bool {
        self.shown.is_some()
    }

    pub fn picture(&self) -> Option<Arc<Image>> {
        let image = &self.shown.as_ref()?.image;
        let png = as_png(image).inspect_err(|why| tracing::warn!("couldn't keep a screen: {why}"));
        Some(Arc::new(Image::from_bytes(ImageFormat::Png, png.ok()?)))
    }

    pub fn is_now(&mut self, its: &OnScreen, window: &mut Window, cx: &mut Context<Self>) {
        self.name = its.title.clone().into();
        self.looks = its.looks;
        self.viewer.takes_turns(its.takes_turns);
        self.is_at(its.address.as_deref(), window, cx);
        cx.notify();
    }

    fn is_at(&mut self, address: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(address) = address else {
            self.field = None;
            return;
        };
        let is_new = self.field.is_none();
        let field = self.field.get_or_insert_with(|| {
            let field =
                cx.new(|cx| InputState::new(window, cx).placeholder("Open a port or a URL"));
            let goes = |screen: &mut Self,
                        field: &Entity<InputState>,
                        event: &InputEvent,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
                let InputEvent::PressEnter { .. } = event else {
                    return;
                };
                if let Some(to) = read_url(&field.read(cx).value()) {
                    screen.does(Input::Go { to }, cx);
                    screen.focus.focus(window, cx);
                }
            };
            cx.subscribe_in(&field, window, goes).detach();
            field
        });
        if is_new || self.address != address {
            self.address = address.to_owned();
            field.update(cx, |field, cx| {
                field.set_value(address.to_owned(), window, cx);
            });
        }
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut frames = self.link.follow_screen(FollowScreen {
            thread: self.thread,
            by: self.by.clone(),
            id: self.id.clone(),
            takes_video: self.takes_video,
        });
        self.was_drawn = true;
        let shows = cx.spawn_in(window, async move |screen, cx| {
            let video = Arc::new(Mutex::new(None));
            while let Some(frame) = frames.next().await {
                let is_late = frames.has_more();
                let Ok(drawn) = cx.update(|_, cx| match frame.picture {
                    Picture::Jpeg if is_late => Task::ready(Ok(None)),
                    Picture::Jpeg => decode(frame, cx),
                    Picture::H264 => decode_video(frame, video.clone(), is_late, cx),
                }) else {
                    return;
                };
                let shown = match drawn.await {
                    Ok(Some(shown)) => shown,
                    Ok(None) => continue,
                    Err(why) => {
                        tracing::warn!("a screen goes on with pictures: {why}");
                        let _ = screen.update(cx, |screen, cx| {
                            screen.takes_video = false;
                            screen.following = None;
                            cx.notify();
                        });
                        return;
                    }
                };
                let kept = screen.update_in(cx, |screen, window, cx| {
                    screen.show(shown, window, cx);
                });
                if kept.is_err() {
                    return;
                }
            }
        });
        let until_its_hidden = cx.spawn(async move |screen, cx| {
            loop {
                cx.background_executor().timer(LOOKS_IF_ITS_DRAWN).await;
                let was_drawn = screen.update(cx, |screen, cx| {
                    let was_drawn = std::mem::take(&mut screen.was_drawn);
                    if was_drawn {
                        cx.notify();
                    } else {
                        screen.following = None;
                    }
                    was_drawn
                });
                if !was_drawn.unwrap_or(false) {
                    return;
                }
            }
        });
        self.following = Some([shows, until_its_hidden]);
    }

    fn show(&mut self, shown: Shown, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = self.shown.replace(shown) {
            let _ = window.drop_image(before.image);
        }
        cx.notify();
    }

    fn does(&mut self, input: Input, cx: &mut Context<Self>) {
        self.viewer.does(input);
        self.send(cx);
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let Some((in_turn, inputs)) = self.viewer.next_to_send() else {
            return;
        };
        let (by, id) = (self.by.clone(), self.id.clone());
        let points = points(&inputs);
        let sent = self.link.ask(UseScreen {
            thread: self.thread,
            by,
            id,
            inputs,
            in_turn: Some(in_turn),
        });
        cx.spawn(async move |screen, cx| {
            let sent = sent.await;
            let _ = screen.update(cx, |screen, cx| {
                screen.viewer.arrived(in_turn, sent.is_ok());
                match sent {
                    Ok(said) => {
                        if points {
                            let pointed = said.as_deref().and_then(attached::pointed);
                            pointed.into_iter().for_each(|it| cx.emit(Pointed(it)));
                        } else if let Some(text) = said {
                            #[expect(
                                clippy::disallowed_methods,
                                reason = "the text is still selected"
                            )]
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                        screen.send(cx);
                    }
                    Err(why) => tracing::warn!("couldn't use a screen: {why}"),
                }
            });
        })
        .detach();
    }

    fn shows_size(&self) -> Option<(u32, u32)> {
        let size = self.shown.as_ref()?.size;
        Some((size.width.as_f32() as u32, size.height.as_f32() as u32))
    }

    fn mouse(
        &mut self,
        is: MouseIs,
        at: Point<Pixels>,
        which: Option<MouseButton>,
        clicks: usize,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let is_dragging = self.pressed.is_some();
        let at = if is_dragging {
            nearest(self.bounds, at)
        } else {
            at
        };
        let its = self.shown.as_ref().map(|shown| shown.size);
        let Some((x, y)) = its.and_then(|its| within(self.bounds, its, at)) else {
            return;
        };
        match is {
            MouseIs::Down => self.pressed = which,
            MouseIs::Up if self.pressed != which => return,
            MouseIs::Up => self.pressed = None,
            MouseIs::Moved => {}
        }
        let input = Input::Mouse {
            is,
            x,
            y,
            button: which.and_then(button),
            clicks,
            held: held(modifiers),
            on: self.shows_size(),
        };
        self.does(input, cx);
    }

    fn begins(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.began = Some(Began {
            at: event.position,
            which: event.button,
            modifiers: event.modifiers,
        });
        cx.stop_propagation();
    }

    fn drags(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let is_far = |began: &mut Began| {
            let went = event.position - began.at;
            went.magnitude() > DRAGS_FROM
        };
        if let Some(Began {
            at,
            which,
            modifiers,
        }) = self.began.take_if(is_far)
        {
            self.mouse(MouseIs::Down, at, Some(which), 1, modifiers, cx);
        }
        if self.pressed.is_some() {
            let (at, which) = (event.position, self.pressed);
            self.mouse(MouseIs::Moved, at, which, 0, event.modifiers, cx);
        }
    }

    fn lets_go(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let which = Some(event.button);
        let Some(began) = self.began.take() else {
            return self.mouse(MouseIs::Up, event.position, which, 1, event.modifiers, cx);
        };
        let its = self.shown.as_ref().map(|shown| shown.size);
        let at = its.and_then(|its| within(self.bounds, its, began.at));
        if let Some((x, y)) = at.filter(|_| began.which == MouseButton::Left) {
            self.does(Input::Point { x, y }, cx);
        }
    }

    fn scrolled(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let its = self.shown.as_ref().map(|shown| shown.size);
        let Some((x, y)) = its.and_then(|its| within(self.bounds, its, event.position)) else {
            return;
        };
        let by = event.delta.pixel_delta(LINE);
        let input = Input::Wheel {
            x,
            y,
            dx: -by.x.as_f32(),
            dy: -by.y.as_f32(),
            held: held(event.modifiers),
            on: self.shows_size(),
        };
        cx.stop_propagation();
        self.does(input, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        cx.stop_propagation();
        let modifiers = keystroke.modifiers;
        let is_plain = modifiers.secondary(cx) && modifiers.number_of_modifiers() == 1;
        let input = match keystroke.key.as_str() {
            "c" if is_plain => Input::Copy { cut: false },
            "x" if is_plain => Input::Copy { cut: true },
            "v" if modifiers.secondary(cx) => {
                let its = cx.read_from_clipboard().and_then(|item| item.text());
                let Some(text) = its else { return };
                Input::Text { text }
            }
            _ => pressed(keystroke),
        };
        self.does(input, cx);
    }
}

fn decode(frame: Frame, cx: &App) -> Task<Result<Option<Shown>, CantDecode>> {
    let renderer = cx.svg_renderer();
    cx.background_spawn(async move {
        let size = size(px(frame.width as f32), px(frame.height as f32));
        let picture = Image::from_bytes(ImageFormat::Jpeg, frame.bytes.0);
        let image = picture.to_image_data(renderer);
        let image = image.inspect_err(|why| tracing::warn!("couldn't draw a screen: {why}"));
        Ok(image.ok().and_then(|image| shown(image, size)))
    })
}

fn shown(image: Arc<RenderImage>, size: Size<Pixels>) -> Option<Shown> {
    let is_there = size.width > px(0.) && size.height > px(0.);
    is_there.then_some(Shown { image, size })
}

fn as_png(image: &RenderImage) -> image::ImageResult<Vec<u8>> {
    let size = image.size(0).map(|side| side.0.cast_unsigned());
    let mut pixels = image.as_bytes(0).unwrap_or_default().to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let mut png = vec![];
    PngEncoder::new(&mut png).write_image(
        &pixels,
        size.width,
        size.height,
        ExtendedColorType::Rgba8,
    )?;
    Ok(png)
}

fn decode_video(
    frame: Frame,
    video: Arc<Mutex<Option<Decoder>>>,
    is_late: bool,
    cx: &App,
) -> Task<Result<Option<Shown>, CantDecode>> {
    cx.background_spawn(async move {
        let mut video = video.lock().unwrap();
        let decoded = match &mut *video {
            Some(decoder) => decoder.decode(&frame.bytes.0),
            None => Decoder::new().and_then(|new| video.insert(new).decode(&frame.bytes.0)),
        };
        let Some(pixels) = decoded?.filter(|_| !is_late) else {
            return Ok(None);
        };
        let size = size(px(frame.width as f32), px(frame.height as f32));
        let pixels = RgbaImage::from_raw(pixels.width, pixels.height, pixels.bgra);
        Ok(pixels.and_then(|pixels| {
            let image = RenderImage::new([image::Frame::new(pixels)]);
            shown(Arc::new(image), size)
        }))
    })
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.was_drawn = true;
        if self.following.is_none() {
            self.follow(window, cx);
        }
        let look = look(cx);
        let shown = self.shown.as_ref();
        let shown = shown.map(|shown| (shown.image.clone(), shown.size));
        let is_focused = self.focus.is_focused(window);
        let starting = (self.is_slow && shown.is_none()).then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(ui::busy("Starting", cx))
        });
        let screen = cx.entity();
        let paint = move |bounds: Bounds<Pixels>, _: (), window: &mut Window, cx: &mut App| {
            let Some((image, its)) = shown else { return };
            let bounds = fitted(bounds, its);
            screen.update(cx, |screen, _| screen.bounds = bounds);
            let round = Corners::all(px(6.));
            let _ = window.paint_image(bounds, bounds, round, image, 0, false);
            let edge = if is_focused { look.focus } else { look.line };
            window.paint_quad(outline(bounds, edge, BorderStyle::Solid).corner_radii(round));
        };
        let looks = self.looks;
        let area = div()
            .id("screen")
            .role(Role::Image)
            .named(format!("{} screen", self.name))
            .size_full()
            .overflow_hidden()
            .when(!looks, |area| {
                area.key_context("Terminal")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(|screen, event, _, cx| screen.key(event, cx)))
            })
            .on_scroll(cx.listener(|screen, event, _, cx| screen.scrolled(event, cx)))
            .on_mouse_move(cx.listener(|screen, event: &MouseMoveEvent, _, cx| {
                if screen.looks {
                    return screen.drags(event, cx);
                }
                let (at, held) = (event.position, event.modifiers);
                screen.mouse(MouseIs::Moved, at, event.pressed_button, 0, held, cx);
            }));
        let all = [MouseButton::Left, MouseButton::Middle, MouseButton::Right];
        let area = all.into_iter().fold(area, |area, which| {
            let down = move |screen: &mut Self,
                             event: &MouseDownEvent,
                             window: &mut Window,
                             cx: &mut Context<Self>| {
                if screen.looks {
                    return screen.begins(event, cx);
                }
                screen.focus.focus(window, cx);
                let (at, held) = (event.position, event.modifiers);
                screen.mouse(MouseIs::Down, at, Some(which), event.click_count, held, cx);
            };
            let up = move |screen: &mut Self,
                           event: &MouseUpEvent,
                           _: &mut Window,
                           cx: &mut Context<Self>| {
                if screen.looks {
                    return screen.lets_go(event, cx);
                }
                let (at, held) = (event.position, event.modifiers);
                screen.mouse(MouseIs::Up, at, Some(which), event.click_count, held, cx);
            };
            area.on_mouse_down(which, cx.listener(down))
                .on_mouse_up(which, cx.listener(up))
                .on_mouse_up_out(which, cx.listener(up))
        });
        area.relative()
            .child(canvas(|_, _, _| (), paint).size_full())
            .children(starting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_click_lands_where_it_was_made() {
        let its = size(px(1280.), px(800.));
        let panel = Bounds::new(point(px(100.), px(50.)), size(px(640.), px(900.)));
        let shown = fitted(panel, its);
        assert_eq!(shown.size, size(px(640.), px(400.)));
        let at = |x: f32, y: f32| within(shown, its, point(px(x), px(y)));
        assert_eq!(at(100., 50.), Some((0., 0.)));
        assert_eq!(at(420., 250.), Some((640., 400.)));
        assert_eq!(at(420., 500.), None);
        let let_go = nearest(shown, point(px(420.), px(500.)));
        assert_eq!(within(shown, its, let_go), Some((640., 798.)));
        let wide = Bounds::new(point(px(0.), px(0.)), size(px(1480.), px(900.)));
        let shown = fitted(wide, its);
        assert_eq!((shown.origin.x, shown.size), (px(100.), its));
    }

    #[test]
    fn a_picture_you_keep_has_the_colors_you_saw() {
        let bgra = [[10, 20, 30, 255], [40, 50, 60, 255]].concat();
        let pixels = RgbaImage::from_raw(2, 1, bgra).unwrap();
        let png = as_png(&RenderImage::new([image::Frame::new(pixels)])).unwrap();
        let kept = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(kept.as_raw()[..], [30, 20, 10, 255, 60, 50, 40, 255]);
    }

    #[test]
    fn keys_are_named_as_a_page_names_them() {
        let press = |key: &'static str| {
            let keystroke = Keystroke::parse(key).unwrap().with_simulated_ime();
            let Input::Key { key, text, held } = pressed(&keystroke) else {
                panic!("{key}")
            };
            (key, text, held.ctrl, held.shift)
        };
        let typed = |key: &str, text: &str| (key.to_owned(), Some(text.to_owned()), false, false);
        assert_eq!(press("a"), typed("a", "a"));
        assert_eq!(press("space"), typed(" ", " "));
        assert_eq!(press("enter"), typed("Enter", "\r"));
        assert_eq!(press("left"), ("ArrowLeft".into(), None, false, false));
        assert_eq!(press("shift-tab"), ("Tab".into(), None, false, true));
        assert_eq!(press("ctrl-a"), ("a".into(), None, true, false));
    }
}
