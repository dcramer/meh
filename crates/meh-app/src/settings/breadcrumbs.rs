use crate::{
    Confirm,
    shell::{At, Shell},
    theme::look,
    ui::{
        self, heading,
        rows::{Head, chevron},
    },
    ui_inspector::Named as _,
};
use gpui_kit::*;
use meh_client::sidebar::Page;
use meh_link::api::Index;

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

    pub(crate) fn parent_in_settings(self, index: &Index) -> Option<Self> {
        let immediate = match self {
            Self::KeyModels(key) => index
                .state
                .paid_with(key)
                .next()
                .map(|(id, _)| Self::Profile(*id)),
            Self::AddConnector(project) => Some(Self::Project(project)),
            Self::ConnectorTools(whose) => Some(Self::of(whose)),
            Self::ThreadsOn(device) => Some(Self::Device(device)),
            _ => None,
        };
        immediate
            .filter(|at| at.is_in(index))
            .or_else(|| self.above().pop().map(|(_, at)| at))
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
    let words = heading(name).id(("above", to.above().len())).named(label);
    ui::text_link(words, &look)
        .flex_none()
        .px(px(RING_AND_ROOM - 1.))
        .mx(px(-RING_AND_ROOM))
        .my(px(-1.))
        .rounded(ui::corner::CONTROL)
        .text_color(look.quiet)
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

    #[test]
    fn parent_in_settings_steps_up_through_every_level() {
        use meh_link::{
            api::Index,
            keys::DeviceKey,
            pairing::DeviceKind,
            shared::{Connector, Device, McpServer, Profile, Project, ProjectScope, SourceHash},
        };
        use meh_proto::{
            extension::InstalledExtension,
            id::{ArtifactId, KeyId, ProfileId, ThreadId},
            profile::{Account, Harness},
        };

        let mut index = Index::default();
        let device = DeviceId::made_at(1);
        index.state.devices.insert(
            device,
            Device::new(
                "laptop".into(),
                DeviceKind::Computer,
                DeviceKey::generate().public(),
            ),
        );
        let project = ProjectId::made_at(2);
        index.state.projects.insert(
            project,
            Project {
                name: "meh".into(),
                ..Project::default()
            },
        );
        let key = KeyId::made_at(3);
        let profile = ProfileId::made_at(4);
        index.state.profiles.insert(
            profile,
            Profile {
                name: "OpenRouter".into(),
                harness: Harness::ClaudeCode,
                account: Account::Provider {
                    key,
                    provider: "openrouter".into(),
                    ends: String::new(),
                    account: None,
                },
                group: None,
            },
        );
        let connector = ConnectorId::made_at(5);
        index.state.connectors.insert(
            connector,
            Connector {
                name: "Linear".into(),
                server: McpServer::Http {
                    url: "https://mcp.linear.app/mcp".into(),
                    secrets: Default::default(),
                    sign_in: false,
                },
                used_in: ProjectScope::default(),
            },
        );
        let sentry: ExtensionId = "sentry".parse().unwrap();
        let kept = InstalledExtension::without_files(&meh_bundle::package("sentry"));
        index.state.extensions.insert("sentry".into(), kept);
        let source_hash = SourceHash::try_from("0000000000000000".to_owned()).unwrap();

        assert_eq!(At::Licenses.parent_in_settings(&index), Some(At::Credits));
        assert_eq!(
            At::Credits.parent_in_settings(&index),
            Some(At::Settings(Page::General))
        );
        assert_eq!(
            At::Words.parent_in_settings(&index),
            Some(At::Settings(Page::General))
        );
        assert_eq!(
            At::KeyModels(key).parent_in_settings(&index),
            Some(At::Profile(profile))
        );
        assert_eq!(
            At::Profile(profile).parent_in_settings(&index),
            Some(At::Settings(Page::Profiles))
        );
        assert_eq!(
            At::AddConnector(project).parent_in_settings(&index),
            Some(At::Project(project))
        );
        assert_eq!(
            At::Project(project).parent_in_settings(&index),
            Some(At::Settings(Page::Projects))
        );
        assert_eq!(
            At::ConnectorTools(connector.into()).parent_in_settings(&index),
            Some(At::Connector(connector))
        );
        assert_eq!(
            At::Connector(connector).parent_in_settings(&index),
            Some(At::Settings(Page::Connectors))
        );
        assert_eq!(
            At::FoundConnectors.parent_in_settings(&index),
            Some(At::Settings(Page::Connectors))
        );
        assert_eq!(
            At::ConnectorTools(sentry.into()).parent_in_settings(&index),
            Some(At::ExtensionSettings(sentry))
        );
        assert_eq!(
            At::ExtensionSettings(sentry).parent_in_settings(&index),
            Some(At::Settings(Page::Extensions))
        );
        assert_eq!(
            At::ThreadsOn(device).parent_in_settings(&index),
            Some(At::Device(device))
        );
        assert_eq!(
            At::Device(device).parent_in_settings(&index),
            Some(At::Settings(Page::Devices))
        );
        assert_eq!(
            At::Skills(source_hash).parent_in_settings(&index),
            Some(At::Settings(Page::Skills))
        );

        let empty = Index::default();
        assert_eq!(
            At::KeyModels(key).parent_in_settings(&empty),
            Some(At::Settings(Page::Profiles))
        );
        assert_eq!(
            At::AddConnector(project).parent_in_settings(&empty),
            Some(At::Settings(Page::Projects))
        );
        assert_eq!(
            At::ConnectorTools(connector.into()).parent_in_settings(&empty),
            Some(At::Settings(Page::Connectors))
        );
        assert_eq!(
            At::ConnectorTools(sentry.into()).parent_in_settings(&empty),
            Some(At::Settings(Page::Extensions))
        );
        assert_eq!(
            At::ThreadsOn(device).parent_in_settings(&empty),
            Some(At::Settings(Page::Devices))
        );

        for page in Page::ALL {
            assert_eq!(At::Settings(page).parent_in_settings(&index), None);
        }
        for outside in [
            At::Nothing,
            At::Thread(ThreadId::made_at(1)),
            At::New(None),
            At::Notifications,
            At::Automations,
            At::Activity,
            At::Extension(project, sentry, None),
            At::PageOfAccount(sentry, None),
            At::Artifact(ArtifactId::made_at(1)),
        ] {
            assert_eq!(outside.parent_in_settings(&index), None, "{outside:?}");
        }
    }
}
