use crate::{
    Confirm,
    shell::{At, Shell},
    theme::look,
    ui::{
        self, Ring as _, heading,
        rows::{Head, chevron},
    },
    ui_inspector::Named as _,
};
use gpui_kit::*;
use meh_client::sidebar::Page;

const RING_AND_ROOM: f32 = 4.;
const LONGEST_NAME: Pixels = px(240.);

impl At {
    fn above(self) -> Vec<(&'static str, Self)> {
        let general = (Page::General.name(), Self::Settings(Page::General));
        match self {
            Self::Settings(_) => vec![],
            Self::Licenses => vec![general, ("Credits", Self::Credits)],
            _ => {
                let page = self.page().into_iter();
                page.map(|page| (page.name(), Self::Settings(page)))
                    .collect()
            }
        }
    }
}

impl Head {
    pub fn below(self, at: At, shell: &WeakEntity<Shell>, cx: &App) -> Self {
        let above = at.above().into_iter();
        self.trail(above.flat_map(|(name, to)| {
            let crumb = crumb(name, to, shell.clone(), cx).into_any_element();
            [crumb, chevron(cx).flex_none().into_any_element()]
        }))
    }

    pub fn within(self, name: &str, to: At, shell: &WeakEntity<Shell>, cx: &App) -> Self {
        let crumb = crumb(name.to_owned(), to, shell.clone(), cx);
        let crumb = crumb.max_w(LONGEST_NAME).truncate().into_any_element();
        self.trail([crumb, chevron(cx).flex_none().into_any_element()])
    }
}

fn crumb(
    name: impl Into<SharedString>,
    to: At,
    shell: WeakEntity<Shell>,
    cx: &App,
) -> Stateful<Div> {
    let (look, name) = (look(cx), name.into());
    let go = move |window: &mut Window, cx: &mut App| {
        let _ = shell.update(cx, |shell, cx| shell.go(to, window, cx));
    };
    let label = format!("Back to {name}");
    heading(name)
        .id(("above", to.above().len()))
        .role(Role::Link)
        .named(label)
        .tab_index(0)
        .flex_none()
        .px(px(RING_AND_ROOM - 1.))
        .mx(px(-RING_AND_ROOM))
        .my(px(-1.))
        .rounded(ui::corner::CONTROL)
        .text_color(look.quiet)
        .cursor_pointer()
        .hover(|style| style.text_color(look.text))
        .ring(look.focus)
        .on_action({
            let go = go.clone();
            move |_: &Confirm, window, cx| go(window, cx)
        })
        .on_click(move |_, window, cx| go(window, cx))
}

#[cfg(test)]
mod tests {
    use super::{At, Page};
    use meh_proto::{
        extension::ExtensionId,
        id::{ConnectorId, DeviceId, ProjectId},
    };

    fn names(at: At) -> Vec<&'static str> {
        at.above().into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn a_page_inside_another_leads_back_to_it() {
        let device = At::Device(DeviceId::made_at(1));
        assert_eq!(device.above(), [("Devices", At::Settings(Page::Devices))]);
        let tools = At::ConnectorTools(ConnectorId::made_at(1).into());
        assert_eq!(names(tools), ["Connectors"]);
        let sentry: ExtensionId = "sentry".parse().unwrap();
        for at in [At::of(sentry.into()), At::ConnectorTools(sentry.into())] {
            assert_eq!(names(at), ["Extensions"]);
        }
        assert_eq!(names(At::ExtensionRepositories), ["Extensions"]);
        assert_eq!(names(At::FoundConnectors), ["Connectors"]);
        let adding = At::AddConnector(ProjectId::made_at(1));
        assert_eq!(names(adding), ["Projects"]);
        assert_eq!(names(At::Credits), ["General"]);
        assert_eq!(names(At::Words), ["General"]);
        assert_eq!(names(At::Licenses), ["General", "Credits"]);
    }

    #[test]
    fn a_page_in_the_sidebar_has_nothing_above_it() {
        for page in Page::ALL {
            assert!(At::Settings(page).above().is_empty());
        }
        assert!(At::Notifications.above().is_empty());
    }
}
