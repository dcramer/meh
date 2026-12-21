use super::fit::Act;
use crate::{
    look::{button_ground, look},
    names::Named as _,
    rows::{Row, group, needs_you, section_with},
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{
    connectors::{Row as Connector, Skill, ToReview},
    skills::details::Which,
};

pub const SEARCH: &str = "connector-skills";

impl Shell {
    pub(in crate::settings) fn what_changed(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let changed = it.skills.changed()?;
        let review = Self::review_button(changed.first, Weight::Main, cx);
        let row = Row::new(changed.words)
            .lead(needs_you(cx))
            .detail(changed.about)
            .control(review);
        Some(group([row.render(cx)]))
    }

    pub(super) fn review_act(&self, skill: &ToReview, cx: &mut Context<Self>) -> Act {
        let whole = Self::review_button(skill.clone(), Weight::Plain, cx);
        let key = SharedString::from(format!("look-at-{}", skill.connector));
        let icon = ui::icon_button(key, "book-open", "Review", &self.holes, cx);
        let icon = icon.bg(button_ground(&look(cx)));
        let icon = Self::reviews(icon, skill.clone(), cx);
        Act {
            words: Some("Review"),
            draw: Box::new(move |is_an_icon| match is_an_icon {
                true => icon.into_any_element(),
                false => whole.into_any_element(),
            }),
        }
    }

    fn review_button(skill: ToReview, weight: Weight, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = SharedString::from(format!("review-{}", skill.connector));
        let named = format!("Review {}", skill.name);
        let button = ui::button(key, "Review", weight, cx).named(named);
        Self::reviews(button, skill, cx)
    }

    fn reviews(button: Stateful<Div>, skill: ToReview, cx: &mut Context<Self>) -> Stateful<Div> {
        button.on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.show_skill(Which::Connector(skill.clone()), None, window, cx);
        }))
    }

    pub(in crate::settings) fn its_skills(
        &mut self,
        it: &Connector,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let all = &it.skills.all;
        if all.is_empty() {
            return None;
        }
        let search = self.search_for(SEARCH, "Search skills", all.len(), window, cx);
        let found = all.iter();
        let found = found.filter(|skill| search.finds(&skill.is.name, &[Some(&skill.about)]));
        let rows: Vec<_> = found.map(|skill| Self::skill_row(skill, cx)).collect();
        let rows = match rows.is_empty() {
            true => vec![Row::new("No skill is called that").render(cx)],
            false => rows,
        };
        let count = ui::quiet(it.skills.how_many(), cx).text_size(ui::CONTROL);
        let field = search.field.map(|field| div().w(px(220.)).child(field));
        let beside = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(count)
            .children(field);
        Some(section_with("Skills", beside, rows))
    }

    fn skill_row(skill: &Skill, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = Row::new(skill.is.name.clone());
        if !skill.can_be_used {
            let why = "Can't be used, since its connector doesn't say what's in it";
            return row.detail(why).render(cx);
        }
        let its = skill.clone();
        let id = SharedString::from(format!("skill-{}", its.is.uri));
        let switch = ui::switch(id, its.is.name.clone(), its.is_on, cx);
        let switch = switch.on_click(cx.listener(move |shell, _, _, cx| {
            shell.switch_skill(&its, cx);
        }));
        let of = Which::Connector(skill.is.clone());
        let open = SharedString::from(format!("open-{}", skill.is.uri));
        let row = match skill.is.has_changed {
            true => row.lead(needs_you(cx)),
            false => row,
        };
        row.detail(skill.about.clone())
            .in_brief()
            .control(switch)
            .opens(
                open,
                cx.listener(move |shell, _, window, cx| {
                    shell.show_skill(of.clone(), None, window, cx);
                }),
            )
            .render(cx)
    }
}
