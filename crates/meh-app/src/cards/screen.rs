use super::{CardEvent, CardMenuLine, OpenCard, OpenCardArgs, RenderCardCtx, watch};
use crate::{
    app_state::AppState,
    screen::{Did, Screen},
    shell::Shell,
    theme::look,
    ui, ui_inspector,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::drafts::Of;
use meh_link::api::{Button, OnScreen};
use meh_proto::id::ThreadId;
use meh_screens::viewport::is_below;

struct ScreenCardView {
    thread: ThreadId,
    by: String,
    id: String,
    hub: Entity<AppState>,
    screen: Entity<Screen>,
    its: OnScreen,
    is_shown: bool,
    _watching: Subscription,
}

impl EventEmitter<CardEvent> for ScreenCardView {}

impl ScreenCardView {
    fn new(
        live: meh_client::live_sessions::LiveSessions,
        thread: ThreadId,
        by: String,
        id: String,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let its = args
            .on_screen
            .iter()
            .find(|it| it.by == by && it.id == id)
            .cloned()
            .unwrap_or_else(|| OnScreen {
                by: by.clone(),
                id: id.clone(),
                title: args.tab.map(|tab| tab.name.clone()).unwrap_or_default(),
                ..OnScreen::default()
            });
        let of = Of::note(thread);
        let unsaid = args.hub.read(cx).board.drafts().text(&of).to_owned();
        let screen = cx.new(|cx| Screen::new(live, thread, its.clone(), unsaid, args.holes, cx));
        screen.update(cx, |screen, cx| {
            screen.is_now(&its, window, cx);
            screen.pause(window, cx);
        });
        let watching = cx.subscribe_in(
            &screen,
            window,
            move |_, screen, did: &Did, _, cx| match did {
                Did::Noted(things, text) => cx.emit(CardEvent::SayFromScreen {
                    thread,
                    things: things.clone(),
                    text: text.clone(),
                    screen: screen.clone(),
                }),
                Did::Wrote(text) => cx.emit(CardEvent::DraftNote {
                    thread,
                    text: text.clone(),
                }),
                Did::Pictured(picture) => cx.emit(CardEvent::AttachPicture(picture.clone())),
            },
        );
        Self {
            thread,
            by,
            id,
            hub: args.hub,
            screen,
            its,
            is_shown: false,
            _watching: watching,
        }
    }

    fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_shown = true;
        let live = self.hub.read(cx).live();
        self.screen
            .update(cx, |screen, cx| screen.resume(live, window, cx));
    }

    fn hidden(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_shown = false;
        self.screen
            .update(cx, |screen, cx| screen.pause(window, cx));
    }

    fn sync_on_screen(
        &mut self,
        on_screen: &[OnScreen],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(its) = on_screen
            .iter()
            .find(|it| it.by == self.by && it.id == self.id)
            && self.its != *its
        {
            self.its = its.clone();
            self.screen
                .update(cx, |screen, cx| screen.is_now(its, window, cx));
        }
    }

    fn does_button(
        &mut self,
        button: String,
        choice: Option<String>,
        say: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(say) = say {
            cx.emit(CardEvent::SayBelow(say));
            return;
        }
        self.screen
            .update(cx, |screen, cx| screen.press(button, choice, window, cx));
    }

    fn render_body(&self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> AnyElement {
        let its = ctx
            .on_screen
            .iter()
            .find(|it| it.by == self.by && it.id == self.id)
            .unwrap_or(&self.its);
        let is_above = |button: &Button| !is_below(its, &button.id);
        let above = its.buttons.iter().filter(|button| is_above(button));
        let lacks = self.render_what_it_lacks(its, ctx.holes, cx);
        let icons = above.map(|button| self.render_press(button.clone(), ctx, cx));
        let icons: Vec<_> = lacks.into_iter().chain(icons).collect();
        let about = its.about.clone();
        let address = self.screen.read(cx).address_field.clone().map(|field| {
            ui_inspector::field("Address", ui::input(&field).aria_label("Address"))
                .flex_1()
                .min_w_0()
        });
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(28.))
            .gap(px(4.))
            .map(|bar| match address {
                Some(address) => bar.children(icons).child(address),
                None => bar
                    .child(ui::quiet(about, cx).flex_1().min_w_0().truncate())
                    .children(icons),
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(12.))
            .when(ctx.in_tab, |el| el.pt(px(8.)))
            .child(bar)
            .child(div().flex_1().min_h_0().child(self.screen.clone()))
            .into_any_element()
    }

    fn render_what_it_lacks(
        &self,
        its: &OnScreen,
        holes: &ui::Holes,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let words = index.what_a_screen_lacks(self.thread, &its.by)?;
        let id = its.by.parse().ok()?;
        let sign = ui::icon(meh_client::icons::WARNING).text_color(look(cx).needs_you);
        let button = ui::icon_button_with(sign, "screen-lacks", words, holes, cx).on_click(
            cx.listener(move |_, _, _, cx| {
                cx.emit(CardEvent::OpenExtensionSettings(id));
            }),
        );
        Some(button.into_any_element())
    }

    fn render_press(
        &self,
        button: Button,
        ctx: &RenderCardCtx<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("screen-{}", button.id));
        let icon = Some(button.icon.as_str()).filter(|icon| ui::has_icon(icon));
        let (icon, name) = (icon.unwrap_or("circle"), button.name.clone());
        let spots = ctx.spots.clone();
        ui::icon_toggle(id.clone(), icon, name, button.on, ctx.holes, cx)
            .child(ctx.spots.record(id.clone().into()))
            .on_click(cx.listener(move |this, _, window, cx| {
                if button.choices.is_empty() {
                    this.does_button(button.id.clone(), None, button.say.clone(), window, cx);
                    return;
                }
                let at = spots.menu(id.clone());
                let entity = cx.entity();
                let lines = button
                    .choices
                    .iter()
                    .map(|choice| {
                        let entity = entity.clone();
                        let button_id = button.id.clone();
                        let choice_id = choice.id.clone();
                        let say = choice.say.clone();
                        CardMenuLine {
                            label: choice.name.clone(),
                            icon: None,
                            project_icon: None,
                            on: false,
                            danger: false,
                            run: std::rc::Rc::new(move |window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.does_button(
                                        button_id.clone(),
                                        Some(choice_id.clone()),
                                        say.clone(),
                                        window,
                                        cx,
                                    );
                                });
                            }),
                        }
                    })
                    .collect();
                cx.emit(CardEvent::ShowMenu {
                    title: "",
                    at,
                    lines,
                });
            }))
            .into_any_element()
    }
}

pub(crate) struct ScreenCard {
    entity: Entity<ScreenCardView>,
    _watching: [Subscription; 2],
}

impl ScreenCard {
    pub(crate) fn open(
        thread: ThreadId,
        by: String,
        id: String,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Option<Self> {
        let live = args.hub.read(cx).live()?;
        let entity = cx.new(|cx| ScreenCardView::new(live, thread, by, id, args, window, cx));
        let _watching = watch(&entity, window, cx);
        Some(Self { entity, _watching })
    }
}

impl OpenCard for ScreenCard {
    fn can_reopen(&self, cx: &App) -> bool {
        !self.entity.read(cx).screen.read(cx).has_unsent_note()
    }

    fn shown(&mut self, window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.shown(window, cx));
    }

    fn hidden(&mut self, window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.hidden(window, cx));
    }

    fn render(&mut self, ctx: &RenderCardCtx<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
        self.entity.update(cx, |view, cx| {
            view.sync_on_screen(ctx.on_screen, window, cx);
            view.render_body(ctx, cx)
        })
    }

    fn reconnected(&mut self, window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| {
            if !view.is_shown {
                return;
            }
            let live = view.hub.read(cx).live();
            if let Some(live) = live {
                view.screen
                    .update(cx, |screen, cx| screen.resume(Some(live), window, cx));
            }
        });
    }
}
