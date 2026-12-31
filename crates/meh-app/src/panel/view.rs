use super::{
    charts, code,
    host::{ClickFn, ShellViewHost, ViewHost},
    project_pages::WIDEST_TEXT,
    prompts::{self, Typed},
    select,
};
use crate::{
    icon_tiles,
    shell::Shell,
    theme::{AppTheme, look},
    ui::{
        self, Ring as _, Weight, mono,
        rows::{self, group, panel},
    },
    ui_inspector::{self, Named as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{component::input::InputState, *};
use meh_client::{
    formatting,
    views::{
        Leads, SelectControl, To,
        charts::{TimingBar, waterfall_bar, waterfall_ticks},
        icon_beside_address, leads_to,
    },
};
use meh_link::thread_search;
use meh_proto::{
    thread::State,
    ui::{Button, Does, Icon, Row, Tone, View},
};

pub(crate) fn render_view<H: ViewHost>(
    host: &mut H,
    view: &View,
    key: String,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let look = look(cx);
    let card_look = if host.on_panel_ground() {
        look.on_panel()
    } else {
        look
    };
    match view {
        View::Column { children } => {
            let children = render_each(host, children, &key, window, cx);
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .children(children)
                .into_any_element()
        }
        View::Heading { text } => ui::label(text.clone(), cx)
            .pt(px(8.))
            .mb(px(-6.))
            .into_any_element(),
        View::Text { text } => div()
            .w_full()
            .max_w(WIDEST_TEXT)
            .text_size(ui::text::CONTROL)
            .line_height(relative(1.5))
            .child(text.clone())
            .into_any_element(),
        View::Markdown { text } => div()
            .w_full()
            .max_w(WIDEST_TEXT)
            .child(markdown_with(text, &key, host.on_open_link_url(), cx))
            .into_any_element(),
        View::Quiet { text } => ui::quiet(text.clone(), cx)
            .line_height(relative(1.5))
            .into_any_element(),
        View::Status {
            label,
            tone,
            detail,
        } => render_status(label, *tone, detail.as_deref(), cx),
        View::Notice { text, tone, title } => render_notice(text, *tone, title.as_deref(), cx),
        View::CopyField {
            value,
            label,
            open,
            primary,
        } => render_copy_field(
            host,
            value,
            label.as_deref(),
            open.as_deref(),
            *primary,
            &key,
            cx,
        ),
        View::Facts { rows, code } => div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(ui::text::CONTROL)
            .children(rows.iter().map(|(name, value)| {
                let value = if code.contains(name) {
                    mono(value.clone())
                } else {
                    div().child(value.clone())
                };
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_none()
                            .w(px(64.))
                            .text_color(look.quiet)
                            .child(name.clone()),
                    )
                    .child(value.flex_1().min_w_0())
            }))
            .into_any_element(),
        View::Rows {
            rows,
            find,
            total_ms,
        } => render_rows_section(
            host,
            RowsSection {
                heading: None,
                rows,
                find: find.as_deref(),
                total_ms: *total_ms,
            },
            key,
            window,
            cx,
        ),
        View::Diff { path, text } => {
            if let Some(diff) = host.render_panel_diff(path, text, &key, cx) {
                return diff;
            }
            let holes = host.holes();
            code::diff(
                code::StandaloneDiff {
                    path,
                    text,
                    key: &key,
                    wrap: true,
                    limit: code::INITIAL_LINES,
                    on_toggle_wrap: Box::new(|_, _, _| {}),
                    on_open_file: None,
                    on_show_more: Box::new(|_, _, _| {}),
                    on_reply: host.reply_menu_handler(),
                    holes: &holes,
                },
                &card_look,
            )
        }
        View::Code {
            path, text, line, ..
        } => {
            let line = line.map(|line| (line, host.code_highlight(path, line)));
            let name = path.rsplit('/').next();
            let is_said_above = host.trail_last_label() == name && name.is_some();
            code::code(
                path,
                !is_said_above,
                text,
                line,
                &key,
                host.reply_menu_handler(),
                &card_look,
            )
        }
        View::Buttons { buttons } => div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .children(buttons.iter().enumerate().map(|(at, button)| {
                let key = format!("{key}.{at}");
                match Typed::asked_by(button) {
                    Some(typed) => {
                        prompts::render_typed(host, typed, &key, window, cx).into_any_element()
                    }
                    None => render_view_button(host, button, key, cx).into_any_element(),
                }
            }))
            .into_any_element(),
        View::Input {
            placeholder,
            button,
            action,
        } => {
            let typed = Typed::comment(placeholder, button, action);
            prompts::render_typed(host, typed, &key, window, cx).into_any_element()
        }
        View::Pick { .. } => {
            let pick = SelectControl::of(view).map(|pick| select::render_pick(host, pick, key, cx));
            group(pick)
        }
        View::Bars {
            label,
            values,
            first,
            last,
        } => {
            let say = |at: usize| formatting::tokens(values[at].max(0.) as u64);
            let holes = host.holes();
            charts::bars(label, values, [first, last], say, &holes, cx)
        }
        View::Meter { label, percent } => {
            charts::meter(format!("{}.{key}", host.meter_scope()), label, *percent, cx)
        }
        View::Shares { shares } => charts::shares(shares, card_look.panel, cx),
        View::Stats { stats } => charts::stats(stats, card_look.panel, cx),
        View::Chart {
            label,
            labels,
            series,
            markers,
            unit,
        } => {
            let holes = host.holes();
            charts::chart(
                label,
                labels,
                series,
                markers,
                *unit,
                &key,
                card_look.panel,
                &holes,
                cx,
            )
        }
        View::Table { head, rows } => charts::table(head, rows, card_look.panel, cx),
        View::Nothing {
            title,
            text,
            button,
        } => nothing(title, text, cx)
            .children(button.as_ref().map(|button| {
                let key = format!("{key}.button");
                div()
                    .pt(px(8.))
                    .child(render_view_button(host, button, key, cx))
            }))
            .into_any_element(),
        View::Page { .. } => ui::quiet("Nothing is running.", cx).into_any_element(),
        View::Terminal { .. } | View::PullRequest(_) | View::PullRequests { .. } => {
            div().into_any_element()
        }
        View::File { path } => host.render_file(path, cx),
        View::Graph { .. } | View::Html(_) | View::Unknown => {
            ui::quiet("Update meh to see this.", cx).into_any_element()
        }
    }
}

pub(crate) fn find_field<H: ViewHost>(
    host: &mut H,
    key: &str,
    placeholder: &str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let key = format!("find-{key}");
    if let Some(field) = host.inputs_in_view().get(&key) {
        return field.clone();
    }
    let placeholder = placeholder.to_owned();
    let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    host.subscribe_input_change(&field, window, cx);
    host.inputs_in_view().insert(key, field.clone());
    field
}

pub(crate) fn click_of_button<H: ViewHost>(host: &H, button: &Button) -> ClickFn {
    match &button.does {
        Does::Link(url) => host.on_open_link(url.clone()),
        Does::Copy(text) => host.on_copy(text.clone()),
        Does::Prompt(prompt) => host.on_open_prompt(prompt.clone()),
        Does::Destination(dest) => host.on_open_destination(dest.clone()),
        Does::Action(action) => host.on_act(
            action.clone(),
            button.confirm.clone(),
            button.danger,
            button.label.clone(),
            host.view_now(),
        ),
        Does::Unknown => Box::new(|_: &ClickEvent, _: &mut Window, _: &mut App| {}),
    }
}

pub(crate) fn render_view_button<H: ViewHost>(
    host: &H,
    button: &Button,
    key: String,
    cx: &App,
) -> Stateful<Div> {
    let weight = if button.danger && button.primary {
        Weight::Danger
    } else if button.danger {
        Weight::SubtleDanger
    } else if button.primary {
        Weight::Main
    } else if button.quiet {
        Weight::Quiet
    } else {
        Weight::Plain
    };
    let waits = host.waits_in_view(cx);
    let click = click_of_button(host, button);
    let quiet_text = look(cx).quiet;
    ui::button(
        SharedString::from(format!("does-{key}")),
        button.label.clone(),
        weight,
        cx,
    )
    .when(button.quiet && !button.primary && !button.danger, |btn| {
        btn.text_color(quiet_text)
    })
    .min_w_0()
    .max_w_full()
    .children(ui_inspector::room(button.label.clone().into()))
    .when(waits, |button| button.opacity(0.6))
    .on_click(move |event, window, cx| click(event, window, cx))
}

fn render_status(label: &str, tone: Option<Tone>, detail: Option<&str>, cx: &App) -> AnyElement {
    let detail = detail.filter(|s| !s.is_empty());
    if label.is_empty() && detail.is_none() {
        return div().into_any_element();
    }
    let look = look(cx);
    let known_tone = tone.filter(|t| *t != Tone::Unknown);
    let pill = (!label.is_empty()).then(|| {
        let bg = match known_tone {
            Some(t) => look
                .ink
                .blend(charts::tone_colour(t, &look).opacity(if look.dark { 0.16 } else { 0.11 })),
            None => look.raise,
        };
        let fg = if known_tone.is_some() {
            look.text
        } else {
            look.quiet
        };
        div()
            .flex()
            .flex_none()
            .min_w_0()
            .max_w_full()
            .items_center()
            .gap(px(6.))
            .h(px(22.))
            .px(px(9.))
            .rounded_full()
            .bg(bg)
            .text_size(ui::text::NOTE)
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .children(tone_dot(tone, &look))
            .child(div().min_w_0().truncate().child(label.to_owned()))
    });
    let detail_el = detail.map(|text| {
        div()
            .min_w_0()
            .text_size(ui::text::NOTE)
            .line_height(px(18.))
            .text_color(look.quiet)
            .child(text.to_owned())
    });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(10.))
        .children(pill)
        .children(detail_el)
        .into_any_element()
}

fn render_notice(text: &str, tone: Option<Tone>, title: Option<&str>, cx: &App) -> AnyElement {
    let title = title.filter(|s| !s.is_empty());
    if text.is_empty() && title.is_none() {
        return div().into_any_element();
    }
    let look = look(cx);
    let alpha = if look.dark { 0.13 } else { 0.10 };
    let (bg, icon_name, icon_colour) = match tone.filter(|t| *t != Tone::Unknown) {
        Some(Tone::Warn) => (
            look.ink.blend(look.needs_you.opacity(alpha)),
            meh_client::icons::WARNING,
            look.needs_you,
        ),
        Some(Tone::Bad) => (
            look.ink.blend(look.failed.opacity(alpha)),
            "circle-alert",
            look.failed,
        ),
        Some(Tone::Good) => (
            look.ink.blend(look.added.opacity(alpha)),
            "circle-check",
            look.added,
        ),
        None | Some(Tone::Unknown) => (look.raise, "info", look.quiet),
    };
    let text_colour = if title.is_some() {
        look.quiet
    } else {
        look.text
    };
    div()
        .flex()
        .items_start()
        .gap(px(9.))
        .px(px(12.))
        .py(px(9.))
        .rounded(ui::corner::CARD)
        .bg(bg)
        .child(
            div()
                .flex_none()
                .pt(px(2.))
                .child(ui::icon(icon_name).size(px(14.)).text_color(icon_colour)),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .flex_col()
                .gap(px(2.))
                .children(title.map(|t| {
                    div()
                        .text_size(ui::text::NOTE)
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(look.text)
                        .child(t.to_owned())
                }))
                .when(!text.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(ui::text::NOTE)
                            .line_height(px(18.))
                            .text_color(text_colour)
                            .child(text.to_owned()),
                    )
                }),
        )
        .into_any_element()
}

fn render_copy_field<H: ViewHost>(
    host: &H,
    value: &str,
    label: Option<&str>,
    open: Option<&str>,
    primary: bool,
    key: &str,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    let holes = host.holes();
    let label = label.filter(|s| !s.is_empty());
    let open = open.filter(|s| {
        let lower = s.to_ascii_lowercase();
        lower.starts_with("https://") || lower.starts_with("http://")
    });
    let has_value = !value.is_empty();
    let copy_click = host.on_copy(value.to_owned());
    let copy_fg = if primary { look.ink } else { look.text };
    let copy_bg = if primary {
        look.text
    } else {
        crate::theme::button_ground(&look)
    };
    let copy_hover_bg = crate::theme::button_pointed_at(&look);
    let copy_btn = div()
        .id(SharedString::from(format!("copy-field-copy-{key}")))
        .role(Role::Button)
        .named("Copy")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .h(px(28.))
        .px(px(10.))
        .rounded(ui::corner::CONTROL)
        .text_size(ui::text::LABEL)
        .bg(copy_bg)
        .text_color(copy_fg)
        .font_weight(if primary {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .when(has_value, |btn| {
            btn.tab_index(0)
                .cursor_pointer()
                .active(|style| style.opacity(ui::PRESSED))
                .when(primary, |btn| {
                    btn.ring_outside(&look).hover(|style| style.opacity(0.9))
                })
                .when(!primary, |btn| {
                    btn.ring(look.focus)
                        .hover(move |style| style.bg(copy_hover_bg))
                })
                .on_click(move |event, window, cx| copy_click(event, window, cx))
        })
        .when(!has_value, |btn| {
            btn.opacity(0.45).children(ui_inspector::off(true))
        })
        .child(ui::icon("copy").size(px(13.)).text_color(copy_fg))
        .child("Copy");

    let open_btn = open.map(|url| {
        let open_click = host.on_open_link(url.to_owned());
        ui::icon_button(
            SharedString::from(format!("copy-field-open-{key}")),
            "external-link",
            "Open",
            &holes,
            cx,
        )
        .on_click(move |event, window, cx| open_click(event, window, cx))
    });

    let value_el = div()
        .id(SharedString::from(format!("copy-field-value-{key}")))
        .flex_1()
        .min_w_0()
        .truncate()
        .font_family(crate::theme::MONO)
        .text_size(ui::text::NOTE)
        .line_height(px(20.))
        .text_color(if has_value { look.text } else { look.quiet })
        .when(has_value, |el| {
            el.tooltip(ui::tip(value.to_owned(), &holes))
        })
        .child(value.to_owned());

    let well = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(12.))
        .pr(px(5.))
        .py(px(5.))
        .rounded(ui::corner::CARD)
        .bg(look.raise_2)
        .child(value_el)
        .child(copy_btn)
        .children(open_btn);

    match label {
        Some(label) => div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(ui::label(label.to_owned(), cx))
            .child(well)
            .into_any_element(),
        None => well.into_any_element(),
    }
}

fn render_row_button<H: ViewHost>(
    host: &H,
    row: &Row,
    button: &Button,
    key: String,
    cx: &App,
) -> Stateful<Div> {
    let Some(icon) = icon_beside_address(row, button) else {
        return render_view_button(host, button, key, cx);
    };
    let click = click_of_button(host, button);
    let id = SharedString::from(format!("does-{key}"));
    ui::icon_button(id, icon, button.label.clone(), &host.holes(), cx)
        .on_click(move |event, window, cx| click(event, window, cx))
}

fn render_as_a_row<H: ViewHost>(
    host: &mut H,
    view: &View,
    key: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<Stateful<Div>> {
    if let Some(pick) = SelectControl::of(view) {
        return Some(select::render_pick(host, pick, key.to_owned(), cx));
    }
    let View::Buttons { buttons } = view else {
        return None;
    };
    let asks = matches!(&buttons[..], [Button { ask: Some(_), .. }]);
    asks.then(|| {
        let its = render_view(host, view, key.to_owned(), window, cx);
        let ground = if host.on_panel_ground() {
            look(cx).ink
        } else {
            look(cx).panel
        };
        row_of(its, key, ground, cx)
    })
}

pub(crate) fn is_card_row(row: &Row) -> bool {
    !row.trend.is_empty()
        || !row.says.is_empty()
        || !row.buttons.is_empty()
        || row.tone.is_some_and(|tone| tone != Tone::Unknown)
}

pub(crate) fn uses_card_rows(rows: &[Row]) -> bool {
    rows.iter().any(is_card_row) && !rows.iter().any(|row| row.indent > 0)
}

struct RowsSection<'a> {
    heading: Option<&'a str>,
    rows: &'a [Row],
    find: Option<&'a str>,
    total_ms: Option<f64>,
}

fn render_rows_section<H: ViewHost>(
    host: &mut H,
    section: RowsSection<'_>,
    key: String,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let RowsSection {
        heading,
        rows,
        find,
        total_ms,
    } = section;
    let field = find.map(|placeholder| find_field(host, &key, placeholder, window, cx));
    let words = field
        .as_ref()
        .map(|field| field.read(cx).value())
        .unwrap_or_default();
    let found = rows.iter().enumerate();
    let found = found.filter(|(_, row)| has_words(row, &words));
    let keyed = found.map(|(at, row)| (row, format!("{key}.{at}")));
    let waterfall_total = total_ms
        .filter(|total| total.is_finite() && *total > 0.0)
        .filter(|_| rows.iter().any(|row| row.timing.is_some()));
    let found: Vec<_> = if let Some(total) = waterfall_total {
        let mut rendered: Vec<AnyElement> = keyed
            .map(|(row, key)| render_waterfall_row(host, row, total, key, cx))
            .collect();
        if !rendered.is_empty() {
            let mut all = Vec::with_capacity(rendered.len() + 1);
            all.push(render_waterfall_header(total, cx));
            all.append(&mut rendered);
            all
        } else {
            rendered
        }
    } else {
        match uses_card_rows(rows) {
            true => {
                let hub = host.hub();
                let index = &hub.read(cx).index;
                let opens = rows.iter().any(|row| leads_to(index, row).to.is_some());
                let rows: Vec<_> = keyed
                    .map(|(row, key)| render_told_row(host, row, &key, opens, cx))
                    .collect();
                (!rows.is_empty())
                    .then(|| group(rows))
                    .into_iter()
                    .collect()
            }
            false => keyed
                .map(|(row, key)| render_view_row(host, row, key, cx))
                .collect(),
        }
    };
    let none = found.is_empty() && !words.is_empty();
    let header = match (heading, field, find) {
        (Some(title), Some(field), Some(placeholder)) => {
            let name = placeholder.to_owned();
            let input = ui::input(&field).cleanable().aria_label(name.clone());
            let search = div()
                .w(px(230.))
                .max_w_full()
                .flex_none()
                .child(ui_inspector::field(name, input));
            Some(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .pb(px(8.))
                    .child(ui::label(title.to_owned(), cx))
                    .child(search),
            )
        }
        (None, Some(field), Some(placeholder)) => {
            let name = placeholder.to_owned();
            let input = ui::input(&field).cleanable().aria_label(name.clone());
            Some(div().pb(px(8.)).child(ui_inspector::field(name, input)))
        }
        _ => None,
    };
    div()
        .flex()
        .flex_col()
        .when(heading.is_some(), |section| section.pt(px(8.)))
        .children(header)
        .children(found)
        .when(none, |rows| rows.child(ui::quiet("Nothing matches.", cx)))
        .into_any_element()
}

fn render_waterfall_header(total_ms: f64, cx: &App) -> AnyElement {
    let look = look(cx);
    let ticks = waterfall_ticks(total_ms);
    let tick_text = |label: String| {
        div()
            .font_family(crate::theme::MONO)
            .text_size(ui::text::FINE)
            .text_color(look.quiet)
            .font_features(ui::even_digits())
            .whitespace_nowrap()
            .child(label)
    };
    let ruler = div()
        .relative()
        .w(relative(0.38))
        .min_w(px(140.))
        .max_w(px(320.))
        .flex_none()
        .h(px(16.))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(tick_text(ticks[0].clone())),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left(relative(0.25))
                .w(px(56.))
                .ml(px(-28.))
                .flex()
                .justify_center()
                .child(tick_text(ticks[1].clone())),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left(relative(0.5))
                .w(px(56.))
                .ml(px(-28.))
                .flex()
                .justify_center()
                .child(tick_text(ticks[2].clone())),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left(relative(0.75))
                .w(px(56.))
                .ml(px(-28.))
                .flex()
                .justify_center()
                .child(tick_text(ticks[3].clone())),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .child(tick_text(ticks[4].clone())),
        );
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .pb(px(6.))
        .mb(px(2.))
        .border_b_1()
        .border_color(look.line)
        .child(div().flex_1().min_w_0())
        .child(ruler)
        .child(
            div()
                .flex_none()
                .w(px(72.))
                .text_right()
                .text_size(ui::text::FINE)
                .text_color(look.quiet)
                .child("Duration"),
        )
        .into_any_element()
}

fn waterfall_bar_track(bar: Option<TimingBar>, tone: Option<Tone>, look: &AppTheme) -> Div {
    let bar_colour = match tone.filter(|tone| *tone != Tone::Unknown) {
        Some(tone) => charts::tone_colour(tone, look),
        None => look.ring,
    };
    let grid_colour = Rgba {
        a: 0.35,
        ..look.line
    };
    let track = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let track_w = f32::from(bounds.size.width).max(0.0);
            let track_h = f32::from(bounds.size.height).max(0.0);
            if track_w <= 0.0 || track_h <= 0.0 {
                return;
            }
            for frac in [0.25_f32, 0.5, 0.75] {
                let x = bounds.origin.x + px(track_w * frac);
                let mut line = PathBuilder::stroke(px(1.));
                line.move_to(point(x, bounds.origin.y));
                line.line_to(point(x, bounds.origin.y + bounds.size.height));
                if let Ok(path) = line.build() {
                    window.paint_path(path, grid_colour);
                }
            }
            let Some(bar) = bar else {
                return;
            };
            let bar_h = 8.0_f32.min(track_h);
            let y = (track_h - bar_h) / 2.0;
            let bar_w = (bar.width * track_w).max(2.0).min(track_w);
            let bar_x = (bar.left * track_w).min((track_w - bar_w).max(0.0));
            let quad = Bounds::new(
                bounds.origin + point(px(bar_x), px(y)),
                size(px(bar_w), px(bar_h)),
            );
            crate::chart_marks::paint_horizontal_bar_anchored(
                bounds.origin.x,
                quad,
                bar_colour,
                window,
            );
        },
    );
    div()
        .relative()
        .w(relative(0.38))
        .min_w(px(140.))
        .max_w(px(320.))
        .flex_none()
        .h(px(28.))
        .child(track.absolute().inset_0())
}

fn render_waterfall_row<H: ViewHost>(
    host: &H,
    row: &Row,
    total_ms: f64,
    key: String,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    let hub = host.hub();
    let Leads {
        title: name,
        mark,
        to,
    } = leads_to(&hub.read(cx).index, row);
    let mark = mark.map(|mark| render_mark(mark, cx));
    let icon = row.icon.filter(|_| row.thread.is_none());
    let icon = mark.or_else(|| icon.map(|icon| icon_of(host, icon, cx)));
    let dot = tone_dot(row.tone, &look);
    let title = if row.mono {
        mono(name.clone())
    } else {
        div().text_size(ui::text::CONTROL).child(name.clone())
    };
    let title = title.children(ui_inspector::room(name.clone().into()));
    let (bar, has_counts, has_trend) = waterfall_row_parts(row, total_ms);
    let counts = has_counts
        .then_some(row.counts)
        .flatten()
        .map(|(added, removed)| {
            div()
                .flex()
                .flex_none()
                .gap(px(6.))
                .font_family(crate::theme::MONO)
                .text_size(ui::text::NOTE)
                .child(div().text_color(look.added).child(format!("+{added}")))
                .child(div().text_color(look.removed).child(format!("−{removed}")))
        });
    let holes = host.holes();
    let trend = has_trend.then(|| {
        div()
            .pb(px(4.))
            .pl(px(row.indent as f32 * 14. + 22.))
            .child(charts::trend(&row.trend, &key, &holes, cx))
    });
    let left = div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(8.))
        .pl(px(row.indent as f32 * 14.))
        .children(icon)
        .children(dot)
        .child(title.flex_1().min_w_0().truncate())
        .when(!row.detail.is_empty(), |left| {
            left.child(
                div()
                    .flex_none()
                    .max_w(relative(0.45))
                    .truncate()
                    .text_color(look.faint)
                    .text_size(ui::text::NOTE)
                    .font_features(ui::even_digits())
                    .child(row.detail.clone()),
            )
        })
        .children(counts);
    let duration = div()
        .flex_none()
        .w(px(72.))
        .text_right()
        .text_size(ui::text::CONTROL)
        .text_color(look.text)
        .font_features(ui::even_digits())
        .truncate()
        .child(row.says.clone());
    let head = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(30.))
        .child(left)
        .child(waterfall_bar_track(bar, row.tone, &look))
        .child(duration);
    let buttons = buttons_of_row(host, row, &key, cx);
    let body = row.body.clone().map(|body| {
        div()
            .pb(px(6.))
            .pl(px(row.indent as f32 * 14. + 22.))
            .text_size(ui::text::CONTROL)
            .text_color(look.quiet)
            .line_height(relative(1.5))
            .child(body)
    });
    let (is_marked, into_view) = marked_row_decoration(host, row);
    let line = div()
        .id(SharedString::from(format!("row-{key}")))
        .relative()
        .when(is_marked, |line| line.bg(look.raise_2))
        .children(into_view)
        .rounded(ui::corner::CONTROL)
        .child(head)
        .children(trend)
        .children(body)
        .children(buttons);
    match to {
        Some(to) => line
            .role(Role::Button)
            .named(name)
            .tab_index(0)
            .mx(px(-8.))
            .px(px(7.))
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .on_click(follow(host, to))
            .into_any_element(),
        None => line.into_any_element(),
    }
}

fn waterfall_row_parts(row: &Row, total_ms: f64) -> (Option<TimingBar>, bool, bool) {
    let bar = row
        .timing
        .as_ref()
        .and_then(|timing| waterfall_bar(timing, total_ms));
    (bar, row.counts.is_some(), !row.trend.is_empty())
}

fn render_each<H: ViewHost>(
    host: &mut H,
    children: &[View],
    key: &str,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let mut parts = vec![];
    let mut rows = vec![];
    let mut at = 0;
    while at < children.len() {
        let child = &children[at];
        if let View::Heading { text } = child
            && let Some(View::Rows {
                rows: list_rows,
                find: Some(placeholder),
                total_ms,
            }) = children.get(at + 1)
        {
            if !rows.is_empty() {
                parts.push(group(std::mem::take(&mut rows)));
            }
            let rows_key = format!("{key}.{}", at + 1);
            parts.push(render_rows_section(
                host,
                RowsSection {
                    heading: Some(text),
                    rows: list_rows,
                    find: Some(placeholder),
                    total_ms: *total_ms,
                },
                rows_key,
                window,
                cx,
            ));
            at += 2;
            continue;
        }
        let child_key = format!("{key}.{at}");
        if let Some(row) = render_as_a_row(host, child, &child_key, window, cx) {
            rows.push(row);
            at += 1;
            continue;
        }
        if !rows.is_empty() {
            parts.push(group(std::mem::take(&mut rows)));
        }
        parts.push(render_view(host, child, child_key, window, cx));
        at += 1;
    }
    parts.extend((!rows.is_empty()).then(|| group(rows)));
    parts
}

fn render_mark(state: State, cx: &App) -> AnyElement {
    let place = div().flex().flex_none().justify_center().w(ui::MARK);
    let mark = ui::mark(state, state == State::Working, &look(cx), cx);
    place.child(mark).into_any_element()
}

fn follow<H: ViewHost>(host: &H, to: To) -> rows::Open {
    let clicked = host.view_now();
    host.on_open(to, clicked)
}

fn tone_dot(tone: Option<Tone>, look: &AppTheme) -> Option<Div> {
    let tone = tone.filter(|tone| *tone != Tone::Unknown)?;
    Some(ui::dot(charts::tone_colour(tone, look)).size(px(6.)))
}

trait MarksRow {
    fn is_marked(&self, open: Option<&serde_json::Value>) -> bool;
    fn brings_marked_into_view(&self) -> Option<AnyElement>;
}

impl<H: ViewHost> MarksRow for H {
    fn is_marked(&self, open: Option<&serde_json::Value>) -> bool {
        ViewHost::is_marked(self, open)
    }

    fn brings_marked_into_view(&self) -> Option<AnyElement> {
        ViewHost::brings_marked_into_view(self)
    }
}

fn marked_row_decoration(host: &impl MarksRow, row: &Row) -> (bool, Option<AnyElement>) {
    let is_marked = host.is_marked(row.open.as_ref());
    let into_view = is_marked.then(|| host.brings_marked_into_view()).flatten();
    (is_marked, into_view)
}

fn render_told_row<H: ViewHost>(
    host: &H,
    row: &Row,
    key: &str,
    others_open: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let hub = host.hub();
    let Leads { title, mark, to } = leads_to(&hub.read(cx).index, row);
    let state = mark.map(|mark| render_mark(mark, cx));
    let icon = row.icon.filter(|_| row.thread.is_none());
    let icon = icon.map(|icon| icon_of(host, icon, cx));
    let dot = tone_dot(row.tone, &look);
    let buttons = (!row.buttons.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .min_w_0()
            .max_w_full()
            .gap(px(6.))
            .children(row.buttons.iter().enumerate().map(|(at, button)| {
                render_row_button(host, row, button, format!("{key}.b{at}"), cx)
            }))
    });
    let holes = host.holes();
    let counts = row.counts.map(|(added, removed)| {
        div()
            .flex()
            .flex_none()
            .gap(px(6.))
            .font_family(crate::theme::MONO)
            .text_size(ui::text::NOTE)
            .child(div().text_color(look.added).child(format!("+{added}")))
            .child(div().text_color(look.removed).child(format!("−{removed}")))
    });
    let trend = (!row.trend.is_empty()).then(|| charts::trend(&row.trend, key, &holes, cx));
    let says = (!row.says.is_empty()).then(|| charts::number(row.says.clone()).flex_none());
    let mut its = rows::Row::new(title)
        .title_mono(row.mono)
        .detail(row.detail.clone())
        .below(
            row.body
                .clone()
                .map(|body| ui::quiet(body, cx).into_any_element()),
        )
        .show_some(state)
        .show_some(counts)
        .show_some(trend)
        .show_some(says)
        .a_thing()
        .others_open(others_open);
    let is_address = |button| icon_beside_address(row, button).is_some();
    if row.buttons.iter().any(is_address) {
        its = its.on_one_line();
    }
    if let Some(buttons) = buttons {
        its = its.control(buttons);
    }
    its = match (icon, dot) {
        (Some(icon), dot) => its.lead(icon).beside(dot),
        (None, Some(dot)) => its.lead(dot),
        (None, None) => its,
    };
    let (is_marked, into_view) = marked_row_decoration(host, row);
    match to {
        Some(to) => {
            let open = follow(host, to);
            its.opens(SharedString::from(format!("row-{key}")), open)
        }
        None => its,
    }
    .render(cx)
    .relative()
    .when(host.on_panel_ground(), |row| row.bg(look.ink))
    .when(is_marked, |row| row.bg(look.raise_2))
    .children(into_view)
}

fn buttons_of_row<H: ViewHost>(host: &H, row: &Row, key: &str, cx: &App) -> Option<Div> {
    (!row.buttons.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .pt(px(4.))
            .pb(px(8.))
            .children(row.buttons.iter().enumerate().map(|(at, button)| {
                render_row_button(host, row, button, format!("{key}.b{at}"), cx)
            }))
    })
}

fn render_view_row<H: ViewHost>(host: &H, row: &Row, key: String, cx: &App) -> AnyElement {
    let look = look(cx);
    let hub = host.hub();
    let Leads {
        title: name,
        mark,
        to,
    } = leads_to(&hub.read(cx).index, row);
    let mark = mark.map(|mark| render_mark(mark, cx));
    let icon = row.icon.filter(|_| row.thread.is_none());
    let icon = mark.or_else(|| icon.map(|icon| icon_of(host, icon, cx)));
    let dot = tone_dot(row.tone, &look);
    let title = if row.mono {
        mono(name.clone())
    } else {
        div().text_size(ui::text::CONTROL).child(name.clone())
    };
    let title = title.children(ui_inspector::room(name.clone().into()));
    let is_a_place = row.mono && !row.detail.is_empty();
    let holes = host.holes();
    let trend = (!row.trend.is_empty()).then(|| charts::trend(&row.trend, &key, &holes, cx));
    let says = (!row.says.is_empty()).then(|| charts::number(row.says.clone()).flex_none());
    let head = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(28.))
        .children(icon)
        .children(dot)
        .child(match is_a_place {
            true => title.flex_none().max_w(relative(0.6)).truncate(),
            false => title.flex_1().min_w_0().truncate(),
        })
        .when(!row.detail.is_empty(), |head| {
            head.child(
                div()
                    .map(|detail| match is_a_place {
                        true => detail.flex_1().min_w_0().text_right().truncate(),
                        false => detail.flex_none().max_w(relative(0.5)).truncate(),
                    })
                    .text_color(look.faint)
                    .text_size(ui::text::NOTE)
                    .child(row.detail.clone()),
            )
        })
        .children(
            row.counts
                .map(|counts| ui::added_and_removed(counts, &look)),
        )
        .children(trend)
        .children(says);
    let buttons = buttons_of_row(host, row, &key, cx);
    let body = row.body.clone().map(|body| {
        div()
            .pb(px(6.))
            .pl(px(22.))
            .text_size(ui::text::CONTROL)
            .text_color(look.quiet)
            .line_height(relative(1.5))
            .child(body)
    });
    let is_marked = host.is_marked(row.open.as_ref());
    let into_view = is_marked.then(|| host.brings_marked_into_view());
    let line = div()
        .id(SharedString::from(format!("row-{key}")))
        .relative()
        .when(is_marked, |line| line.bg(look.raise_2))
        .children(into_view.flatten())
        .pl(px(row.indent as f32 * 16.))
        .rounded(ui::corner::CONTROL)
        .child(head)
        .children(body)
        .children(buttons);
    match to {
        Some(to) => ui::pressable_row(line, name, &look)
            .mx(px(-8.))
            .px(px(7.))
            .on_click(follow(host, to))
            .into_any_element(),
        None => line.into_any_element(),
    }
}

impl Shell {
    pub fn render_view(
        &mut self,
        view: &View,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let mut host = ShellViewHost::new(self, entity);
        render_view(&mut host, view, key, window, cx)
    }

    pub fn render_view_in_rows(
        &mut self,
        view: &View,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let entity = cx.entity();
        let mut host = ShellViewHost::new(self, entity);
        render_view_in_rows(&mut host, view, key, window, cx)
    }
}

fn render_view_in_rows<H: ViewHost>(
    host: &mut H,
    view: &View,
    key: String,
    window: &mut Window,
    cx: &mut App,
) -> Vec<Stateful<Div>> {
    if let View::Column { children } = view {
        let children = children.iter().enumerate();
        let rows = children.flat_map(|(at, child)| {
            render_view_in_rows(host, child, format!("{key}.{at}"), window, cx)
        });
        return rows.collect();
    }
    if let Some(row) = render_as_a_row(host, view, &key, window, cx) {
        return vec![row];
    }
    let its = render_view(host, view, key.clone(), window, cx);
    let ground = if host.on_panel_ground() {
        look(cx).ink
    } else {
        look(cx).panel
    };
    vec![row_of(its, &key, ground, cx)]
}

fn icon_of(host: &impl ViewHost, icon: Icon, cx: &App) -> AnyElement {
    if icon == Icon::Project
        && let Some(its) = host.project_icon(cx)
    {
        let tile = icon_tiles::project_tile_sized(&its, px(16.), host.hub().read(cx), cx);
        return tile.into_any_element();
    }
    let look = look(cx);
    let (name, colour) = match icon {
        Icon::Folder | Icon::Project => ("folder", look.quiet),
        Icon::File => ("file", look.faint),
        Icon::Passed => ("check", look.quiet),
        Icon::Failed => ("x", look.failed),
        Icon::Running => ("loader-circle", look.quiet),
        Icon::Skipped => ("minus", look.faint),
        Icon::Person => ("user", look.quiet),
        Icon::Unknown => (meh_client::icons::UNKNOWN, look.faint),
    };
    let icon = ui::icon(name).size(px(14.)).text_color(colour);
    icon.into_any_element()
}

fn has_words(row: &Row, words: &str) -> bool {
    let text = format!("{} {}", row.title, row.detail);
    thread_search::score(words, &text, "").is_some()
}

fn row_of(its: AnyElement, key: &str, ground: Rgba, cx: &App) -> Stateful<Div> {
    let id = SharedString::from(format!("row-{key}"));
    let its = div().flex_1().min_w_0().child(its);
    panel(cx).bg(ground).min_h(px(52.)).id(id).child(its)
}

pub(crate) fn nothing(title: &str, text: &str, cx: &App) -> Div {
    div()
        .pt(px(48.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_center()
                .child(title.to_owned()),
        )
        .children((!text.is_empty()).then(|| ui::quiet(text.to_owned(), cx).text_center()))
}

pub(crate) fn markdown_with(
    text: &str,
    key: &str,
    follow: impl Fn(&str, &mut Window, &mut App) + Send + Sync + 'static,
    cx: &App,
) -> AnyElement {
    let id = SharedString::from(format!("text-{key}"));
    let under_code = Some(look(cx).raise_2);
    ui::markdown(
        id,
        text.to_owned(),
        |_| ui::text::CONTROL,
        under_code,
        cx,
        follow,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::ui::Point;
    use std::prelude::v1::test;

    #[test]
    fn card_rows_include_says_trend_buttons_and_known_tone() {
        let plain = Row {
            title: "Plain".into(),
            detail: "Detail".into(),
            ..Row::default()
        };
        assert!(!is_card_row(&plain));
        assert!(!is_card_row(&Row {
            tone: Some(Tone::Unknown),
            ..plain.clone()
        }));
        assert!(is_card_row(&Row {
            says: "12".into(),
            ..plain.clone()
        }));
        assert!(is_card_row(&Row {
            trend: vec![Point {
                value: Some(1.),
                says: "1".into(),
            }],
            ..plain.clone()
        }));
        assert!(is_card_row(&Row {
            buttons: vec![Button::link("Open", "https://example.com")],
            ..plain.clone()
        }));
        assert!(is_card_row(&Row {
            tone: Some(Tone::Good),
            ..plain.clone()
        }));

        let actionable = Row {
            buttons: vec![Button::link("Open", "https://example.com")],
            ..plain.clone()
        };
        let indented = Row {
            indent: 1,
            ..plain.clone()
        };
        assert!(uses_card_rows(&[plain.clone(), actionable.clone()]));
        assert!(
            !uses_card_rows(&[actionable, indented]),
            "indented rows stay on render_view_row"
        );
    }

    #[test]
    fn marked_row_decoration_checks_open_target_and_scroll_marker() {
        struct MarkHost {
            marked: Option<serde_json::Value>,
            brought: std::cell::Cell<usize>,
        }

        impl MarksRow for MarkHost {
            fn is_marked(&self, open: Option<&serde_json::Value>) -> bool {
                open.is_some() && open == self.marked.as_ref()
            }

            fn brings_marked_into_view(&self) -> Option<AnyElement> {
                self.brought.set(self.brought.get() + 1);
                Some(div().into_any_element())
            }
        }

        let target = serde_json::json!({"id": "CALC-4"});
        let host = MarkHost {
            marked: Some(target.clone()),
            brought: std::cell::Cell::new(0),
        };
        let other = Row {
            title: "Other".into(),
            open: Some(serde_json::json!({"id": "PERF-9"})),
            ..Row::default()
        };
        let (is_marked, into_view) = marked_row_decoration(&host, &other);
        assert!(!is_marked);
        assert!(into_view.is_none());
        assert_eq!(host.brought.get(), 0);

        let matched = Row {
            title: "CALC-4".into(),
            open: Some(target),
            ..Row::default()
        };
        let (is_marked, into_view) = marked_row_decoration(&host, &matched);
        assert!(is_marked);
        assert!(into_view.is_some());
        assert_eq!(host.brought.get(), 1);
    }

    #[test]
    fn waterfall_rows_preserve_counts_and_trend_alongside_timing() {
        use meh_proto::ui::RowTiming;

        let timed = Row {
            title: "cargo test".into(),
            counts: Some((12, 3)),
            trend: vec![Point {
                value: Some(62.0),
                says: "62 s".into(),
            }],
            timing: Some(RowTiming {
                start_ms: 10.0,
                duration_ms: 120.0,
            }),
            ..Row::default()
        };
        let (bar, has_counts, has_trend) = waterfall_row_parts(&timed, 500.0);
        assert!(bar.is_some());
        assert!(has_counts);
        assert!(has_trend);

        let untimed = Row {
            title: "plain".into(),
            counts: Some((1, 0)),
            ..Row::default()
        };
        let (bar, has_counts, has_trend) = waterfall_row_parts(&untimed, 500.0);
        assert!(bar.is_none());
        assert!(has_counts);
        assert!(!has_trend);
    }
}
