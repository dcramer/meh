mod annotations;
mod dock;
mod frames;
mod input;
mod keys;
mod paint;
mod viewport;

use crate::{
    Dismiss, motion,
    theme::look,
    ui::{self, Ring as _},
    ui_inspector::Named as _,
};
use frames::{Decodes, Shown};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{live_sessions::LiveSessions, tabs::read_url};
use meh_link::api::{AgentIsAt, Input, OnScreen, Said, screen::FollowScreen, threads::UseScreen};
use meh_proto::id::ThreadId;
use meh_screens::{
    annotation::{AnnotatedElement, Annotation},
    mode::Mode,
    view::{Keeps, Side},
    viewer::{Viewer, asks_what_is_at, asks_what_its_over},
    viewport::{AgentCursor, GLIDES_FOR},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use viewport::{Sight, sides};

const SAYS_IT_STARTS_AFTER: Duration = Duration::from_millis(500);

pub enum Did {
    Noted(Vec<String>, String),
    Pictured(Arc<Image>),
    Wrote(String),
}

impl EventEmitter<Did> for Screen {}

#[derive(Clone, Copy)]
struct Asked {
    at: Side,
    clicks: usize,
    adds: bool,
}

enum Holds {
    Map,
    Button(MouseButton),
    View {
        which: MouseButton,
        from: Point<Pixels>,
        last: Point<Pixels>,
        is_moving: bool,
        asked: Asked,
    },
}

#[derive(Clone, Copy)]
enum Asks {
    Copy,
    Over,
    There(Side),
}

pub struct Screen {
    live: LiveSessions,
    pub thread: ThreadId,
    pub by: String,
    pub id: String,
    its: OnScreen,
    holes: ui::Holes,
    shown: Option<Shown>,
    sight: Sight,
    hand: AgentCursor,
    agent: Option<AgentIsAt>,
    viewer: Viewer,
    mode: Mode,
    holds: Option<Holds>,
    map: Bounds<Pixels>,
    over: Option<AnnotatedElement>,
    rests_at: Option<Point<Pixels>>,
    moved: Instant,
    looked: Instant,
    touched: Point<Pixels>,
    takes_a_breath: Option<Task<()>>,
    asked: Vec<Asked>,
    note: Option<Annotation>,
    unsaid: String,
    field: Option<Entity<InputState>>,
    is_shown: bool,
    awaits_fresh_frame: bool,
    focus: FocusHandle,
    following: Option<[Task<()>; 2]>,
    takes_video: bool,
    is_slow: bool,
    address: String,
    pub address_field: Option<Entity<InputState>>,
    _slow: Task<()>,
}

impl Focusable for Screen {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Screen {
    pub fn new(
        live: LiveSessions,
        thread: ThreadId,
        its: OnScreen,
        unsaid: String,
        holes: ui::Holes,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|screen, cx| {
            if let Some(shown) = screen.shown.take() {
                cx.drop_image(shown.image, None);
            }
        })
        .detach();
        Self {
            live,
            thread,
            by: its.by.clone(),
            id: its.id.clone(),
            its,
            holes,
            shown: None,
            sight: Sight::default(),
            hand: AgentCursor::default(),
            agent: None,
            viewer: Viewer::default(),
            mode: Mode::default(),
            holds: None,
            map: Bounds::default(),
            over: None,
            rests_at: None,
            moved: Instant::now(),
            looked: Instant::now(),
            touched: Point::default(),
            takes_a_breath: None,
            asked: vec![],
            note: None,
            unsaid,
            field: None,
            is_shown: true,
            awaits_fresh_frame: true,
            focus: cx.focus_handle(),
            following: None,
            takes_video: meh_video::is_here(),
            is_slow: false,
            address: String::new(),
            address_field: None,
            _slow: cx.spawn(async move |screen, cx| {
                cx.background_executor().timer(SAYS_IT_STARTS_AFTER).await;
                let _ = screen.update(cx, |screen, cx| {
                    screen.is_slow = true;
                    cx.notify();
                });
            }),
        }
    }

    pub fn press(
        &mut self,
        button: String,
        choice: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.does(Input::Press { button, choice }, window, cx);
    }

    fn picture(&self) -> Option<Arc<Image>> {
        let image = &self.shown.as_ref()?.image;
        let png = frames::as_png(image);
        let png = png.inspect_err(|why| tracing::warn!("couldn't keep a screen: {why}"));
        Some(Arc::new(Image::from_bytes(ImageFormat::Png, png.ok()?)))
    }

    pub fn has_unsent_note(&self) -> bool {
        self.note.is_some()
    }

    pub fn is_now(&mut self, its: &OnScreen, window: &mut Window, cx: &mut Context<Self>) {
        self.its = its.clone();
        self.viewer.now_shows(its);
        if !Mode::all_of(its).contains(&self.mode) {
            self.switches(Mode::Observe, window, cx);
        }
        self.is_at(its.address.as_deref(), window, cx);
        cx.notify();
    }

    fn is_at(&mut self, address: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(address) = address else {
            self.address_field = None;
            return;
        };
        let is_new = self.address_field.is_none();
        let field = self.address_field.get_or_insert_with(|| {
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
                    screen.does(Input::Go { to }, window, cx);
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

    pub fn pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_shown = false;
        self.releases_the_button(window, cx);
        self.holds = None;
        self.is_over_nothing(cx);
        self.takes_a_breath = None;
        self.following = None;
        if !self.is_still() {
            self.awaits_fresh_frame = true;
        }
    }

    pub fn resume(
        &mut self,
        live: Option<LiveSessions>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(live) = live {
            self.live = live;
        }
        self.is_shown = true;
        if !self.is_still() {
            self.awaits_fresh_frame = true;
            if self.following.is_none() {
                self.follow(window, cx);
            }
        }
        cx.notify();
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut frames = self.live.screen(FollowScreen {
            thread: self.thread,
            by: self.by.clone(),
            id: self.id.clone(),
            takes_video: self.takes_video,
            takes_agent: true,
            watch: None,
        });
        let mut agent = frames.agent();
        let shows = cx.spawn_in(window, async move |screen, cx| {
            let decodes = Decodes::default();
            while let Some((frame, drawing)) = frames.next().await {
                let is_late = frames.has_more();
                let Ok(drawn) = cx.update(|_, cx| decodes.draws(frame, is_late, cx)) else {
                    return;
                };
                let shown = match drawn.await {
                    Ok(Some(shown)) => shown,
                    Ok(None) => {
                        drawing.is_over();
                        continue;
                    }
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
                drawing.is_over();
            }
        });
        let sees_the_agent = cx.spawn(async move |screen, cx| {
            while agent.changed().await.is_ok() {
                let now = *agent.borrow_and_update();
                let seen = screen.update(cx, |screen, cx| {
                    screen.agent = now;
                    screen.agent_moved(cx);
                });
                if seen.is_err() {
                    return;
                }
            }
        });
        self.following = Some([shows, sees_the_agent]);
    }

    fn show(&mut self, shown: Shown, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_still() {
            return;
        }
        self.awaits_fresh_frame = false;
        let size = shown.size;
        if let Some(before) = self.shown.replace(shown) {
            let _ = window.drop_image(before.image);
        }
        if self.sight.its != sides(size) {
            self.sight.its = sides(size);
            self.settles_at_once();
        }
        self.looks_again(window, cx);
        cx.notify();
    }

    fn is_still(&self) -> bool {
        self.note.as_ref().is_some_and(|note| note.is_still)
    }

    fn goes_live(&mut self, cx: &mut Context<Self>) {
        if let Some(note) = self.note.as_mut().filter(|note| note.is_still) {
            note.is_still = false;
            if self.is_shown && self.following.is_none() {
                self.awaits_fresh_frame = true;
            }
            cx.notify();
        }
    }

    fn agent_moved(&mut self, cx: &mut Context<Self>) {
        let Some(AgentIsAt { x, y, clicks }) = self.agent.filter(|_| self.note.is_none()) else {
            return;
        };
        self.hand
            .is_now((x, y), clicks, Instant::now(), motion::pace(cx));
        if self.mode != Mode::Interact && self.sight.keeps == Keeps::Agent {
            self.settles(GLIDES_FOR, cx);
        }
        cx.notify();
    }

    fn settles(&mut self, lasts: Duration, cx: &mut Context<Self>) {
        let was = self.sight.aim();
        if let Some(to) = self.belongs_at() {
            self.sight.glides(to, motion::paced(lasts, cx));
            if self.sight.aim() != was {
                self.is_over_nothing(cx);
            }
        }
    }

    fn settles_at_once(&mut self) {
        if let Some(to) = self.belongs_at() {
            self.sight.jumps(to);
        }
    }

    fn belongs_at(&self) -> Option<meh_screens::view::View> {
        let agent = self.hand.at();
        self.sight.belongs_at(&self.its, self.mode, agent)
    }

    fn does(&mut self, input: Input, window: &mut Window, cx: &mut Context<Self>) {
        if !can_send_input(self.awaits_fresh_frame, &input) {
            return;
        }
        self.viewer.does(input);
        self.send(window, cx);
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((in_turn, inputs)) = self.viewer.next_to_send() else {
            return;
        };
        let (by, id) = (self.by.clone(), self.id.clone());
        let asks = match asks_what_is_at(&inputs) {
            Some(at) => Asks::There(at),
            None if asks_what_its_over(&inputs) => Asks::Over,
            None => Asks::Copy,
        };
        let sent = self.live.uses(UseScreen {
            thread: self.thread,
            by,
            id,
            inputs,
            in_turn: Some(in_turn),
        });
        cx.spawn_in(window, async move |screen, cx| {
            let sent = sent.await;
            let _ = screen.update_in(cx, |screen, window, cx| {
                screen.viewer.arrived(in_turn, sent.is_ok());
                match sent {
                    Ok(said) => {
                        screen.heard(asks, said, window, cx);
                        screen.send(window, cx);
                    }
                    Err(why) => tracing::warn!("couldn't use a screen: {why}"),
                }
            });
        })
        .detach();
    }

    fn heard(
        &mut self,
        asks: Asks,
        said: Option<Said>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match asks {
            Asks::There(at) => self.found(at, said.map(Said::pointed), window, cx),
            Asks::Over => {
                let is_there = self.mode == Mode::Annotate && self.rests_at.is_some();
                let over = said.filter(|_| is_there).map(Said::pointed);
                let over = over.and_then(AnnotatedElement::read);
                if self.over != over {
                    self.over = over;
                    cx.notify();
                }
                self.breathes(window, cx);
            }
            Asks::Copy => {
                if let Some(said) = said {
                    #[expect(clippy::disallowed_methods, reason = "the text is still selected")]
                    cx.write_to_clipboard(ClipboardItem::new_string(said.words()));
                }
            }
        }
    }

    fn render_stage(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look(cx);
        let starting = (self.is_slow && self.shown.is_none()).then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(ui::busy("Starting", cx))
        });
        let (measures, paints) = (cx.entity(), cx.entity());
        let measure = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            measures.update(cx, |screen, _| screen.takes_room(bounds, window));
        };
        let paint = move |_: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
            paints.read(cx).paint(window, cx);
            let drags = paints.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    drags.update(cx, |screen, cx| screen.drags(event, window, cx));
                }
            });
        };
        let is_moving = matches!(
            &self.holds,
            Some(Holds::View {
                is_moving: true,
                ..
            })
        );
        let interacts = self.mode == Mode::Interact;
        let area = div()
            .id("screen")
            .role(Role::Image)
            .named(format!("{} screen", self.its.title))
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded(paint::ROUND)
            .overflow_hidden()
            .track_focus(&self.focus)
            .when(!interacts, |area| area.ring(look.faint))
            .when(interacts, |area| area.key_context("Terminal"))
            .when(self.mode == Mode::Annotate, |area| {
                area.cursor(CursorStyle::Crosshair)
            })
            .when(is_moving, |area| area.cursor(CursorStyle::ClosedHand))
            .on_key_down(cx.listener(|screen, event, window, cx| screen.key(event, window, cx)))
            .on_scroll(cx.listener(|screen, event, window, cx| screen.scrolled(event, window, cx)))
            .on_pinch(cx.listener(|screen, event, window, cx| screen.pinched(event, window, cx)))
            .on_hover(cx.listener(|screen, is_over: &bool, _, cx| {
                if !is_over {
                    screen.is_over_nothing(cx);
                }
            }))
            .on_mouse_move(
                cx.listener(|screen, event, window, cx| screen.is_moved(event, window, cx)),
            );
        let all = [MouseButton::Left, MouseButton::Middle, MouseButton::Right];
        let area = all.into_iter().fold(area, |area, which| {
            area.on_mouse_down(
                which,
                cx.listener(move |screen, event, window, cx| {
                    screen.is_pressed(which, event, window, cx);
                }),
            )
        });
        area.child(canvas(measure, paint).size_full())
            .children(starting)
            .children(self.render_tag(window, cx))
            .children(self.render_note(cx))
    }
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_still() || !self.is_shown {
            self.following = None;
        } else if self.following.is_none() {
            self.follow(window, cx);
        }
        let (now, pace) = (Instant::now(), motion::pace(cx));
        let dims = self
            .note
            .as_ref()
            .is_some_and(|note| note.dims(now, pace) < 1.);
        if self.sight.goes_on(now) || self.hand.goes_on(now, pace) || dims {
            window.request_animation_frame();
        }
        let all = [MouseButton::Left, MouseButton::Middle, MouseButton::Right];
        let screen =
            div().size_full().flex().flex_col().on_action(
                cx.listener(|screen, _: &Dismiss, window, cx| screen.escapes(window, cx)),
            );
        let screen = all.into_iter().fold(screen, |screen, which| {
            let up = move |screen: &mut Self,
                           event: &MouseUpEvent,
                           window: &mut Window,
                           cx: &mut Context<Self>| {
                screen.lets_go(which, event, window, cx);
            };
            screen
                .on_mouse_up(which, cx.listener(up))
                .on_mouse_up_out(which, cx.listener(up))
        });
        screen
            .child(self.render_stage(window, cx))
            .child(self.render_dock(cx))
    }
}

fn can_send_input(awaits_fresh_frame: bool, input: &Input) -> bool {
    !awaits_fresh_frame || matches!(input, Input::Go { .. } | Input::Press { .. })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::MouseIs;
    use std::prelude::v1::test;

    #[test]
    fn resumed_screen_rejects_remote_inputs_until_fresh_frame() {
        let click = Input::Mouse {
            is: MouseIs::Down,
            x: 0.5,
            y: 0.5,
            button: None,
            clicks: 1,
            held: Default::default(),
            on: None,
        };
        let text = Input::Text { text: "a".into() };
        let go = Input::Go {
            to: "https://example.com".into(),
        };
        let press = Input::Press {
            button: "back".into(),
            choice: None,
        };
        assert!(!can_send_input(true, &click));
        assert!(!can_send_input(true, &text));
        assert!(can_send_input(true, &go));
        assert!(can_send_input(true, &press));
        assert!(can_send_input(false, &click));
        assert!(can_send_input(false, &text));
    }
}
