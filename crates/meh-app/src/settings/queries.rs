use crate::{
    overlays::Overlay,
    shell::{At, Shell},
};
use gpui_kit::{App, Context};
use meh_client::{
    activity::Asked,
    connectors::{OffersFor, page_of, tools_of},
    provider_keys,
    query::{LiveQueries, LiveQuery, Shows},
    sidebar::Page,
    usage::EachDayKept,
};
use meh_link::{
    api::{
        activity::Activity,
        connectors::{ConnectorPage, GetConnector, Offers},
        devices::GetLoad,
        extensions::{
            GetExtension, GetExtensions,
            view_model::{ExtensionPageView as PageOfOne, ExtensionsView},
        },
        project_guide::{GetProjectGuide, ProjectGuide},
        provider_keys::{GetKeysCredit, GetKeysModels, KeysModels},
        threads::{ArchivedThreads, ListArchived},
        tools::GetConnectorTools,
        usage::UsageKept,
    },
    shared::ToolOwner,
    system_load::LoadReport,
};
use meh_proto::{
    extension::ExtensionId,
    id::{DeviceId, KeyId, ProjectId},
};
use std::sync::Arc;

#[derive(Default)]
pub struct Shown {
    usage: LiveQueries<EachDayKept>,
    activity: Option<LiveQuery<Asked>>,
    loads: LiveQueries<GetLoad>,
    archived: Option<LiveQuery<ListArchived>>,
    guides: LiveQueries<GetProjectGuide>,
    models: LiveQueries<GetKeysModels>,
    credit: LiveQueries<GetKeysCredit>,
    offers: LiveQueries<OffersFor>,
    pages: LiveQueries<GetConnector>,
    tools: LiveQueries<GetConnectorTools>,
    extensions: LiveQueries<GetExtensions>,
    of_extensions: LiveQueries<GetExtension>,
}

impl Shell {
    fn keys_shown(&self, cx: &App) -> Vec<KeyId> {
        let state = &self.hub.read(cx).index.state;
        let shown: Vec<_> = match self.at {
            At::Settings(Page::Profiles) => state.once_for_each_key().collect(),
            At::Profile(id) => state.profiles.get_key_value(&id).into_iter().collect(),
            At::KeyModels(key) => state.paid_with(key).take(1).collect(),
            _ => vec![],
        };
        let shown = shown.into_iter();
        let shown = shown.filter_map(|(_, its)| its.account.provider_key());
        shown.chain(self.key_being_added(cx)).collect()
    }

    pub(super) fn follow_archived(&mut self, cx: &App) {
        let board = &self.hub.read(cx).board;
        let asked = match (self.at, &self.fields.manages) {
            (At::ThreadsOn(_), Some(manages)) => Some(&manages.its.shows),
            _ => None,
        };
        let shown = &mut self.fields.shown.archived;
        match (asked, shown) {
            (None, shown) => *shown = None,
            (Some(asked), Some(shown)) if shown.of() == asked => {}
            (Some(asked), Some(shown)) if shown.of().which == asked.which => {
                shown.turns_to(asked.clone());
            }
            (Some(asked), shown) => *shown = Some(board.shows(asked.clone())),
        }
    }

    pub fn follow_whats_shown(&mut self, cx: &mut Context<Self>) {
        self.follow_archived(cx);
        let at = self.at;
        let keys = self.keys_shown(cx);
        let shows_usage = matches!(at, At::Settings(Page::Profiles) | At::Profile(_));
        let device = match at {
            At::Device(id) if !self.is_a_client(id, cx) => Some(id),
            _ => None,
        };
        let project = match at {
            At::Project(id) => Some(id),
            _ => None,
        };
        let sets_up = self.sets_up_extensions();
        let shows_extensions = at.page() == Some(Page::Extensions) || sets_up;
        let extension = match at {
            At::ExtensionSettings(id) => Some(id),
            _ => None,
        };
        let in_a_dialog = self.page_of_the_dialog(cx);
        let shows_offers = at.offers_connectors() || project.is_some();
        let offers = OffersFor(self.fields.connectors.adds_to.clone());
        let agent = self.lists_models_for();
        let board = &self.hub.read(cx).board;
        let index = &board.index;
        let shown = &mut self.fields.shown;
        shown.usage.are(board, shows_usage.then_some(EachDayKept));
        let asked = &self.fields.activity.asked;
        match &mut shown.activity {
            shown if at != At::Activity => *shown = None,
            Some(shown) if shown.of() == asked => {}
            Some(shown) => shown.turns_to(asked.clone()),
            none => *none = Some(board.shows(asked.clone())),
        }
        shown.loads.are(
            board,
            device.map(|device| GetLoad {
                device,
                knows_spaces: true,
                knows_chats: true,
            }),
        );
        let guide = project.map(|project| GetProjectGuide { project });
        shown.guides.are(board, guide);
        let models = keys.iter().map(|key| GetKeysModels { key: *key, agent });
        shown.models.are(board, models);
        let credit = keys.iter().map(|key| GetKeysCredit { key: *key });
        shown.credit.are(board, credit);
        let extensions = shows_extensions.then_some(GetExtensions {});
        shown.extensions.are(board, extensions);
        if sets_up {
            shown.extensions.are_drawn();
        }
        let pages = extension.into_iter().chain(in_a_dialog);
        let pages = pages.map(|extension| GetExtension { extension });
        shown.of_extensions.are(board, pages);
        if matches!(at, At::Settings(_)) {
            board.brings(&GetExtensions {});
            board.brings(&offers);
        }
        shown.offers.are(board, shows_offers.then_some(offers));
        let whose = at.whose();
        let page = whose.and_then(|id| page_of(index, id));
        shown.pages.are(board, page);
        let page = page.map(|its| shown.pages.without_drawing(&its));
        let page = page.as_ref().and_then(Shows::here);
        let tools = whose.and_then(|id| tools_of(index, id, page.map(|its| &**its)));
        shown.tools.are(board, tools);
        let its = tools.and_then(|its| shown.tools.without_drawing(&its).here().cloned());
        if whose.is_some() {
            self.fields.connectors.follow_tools(its);
        }
        if let Some(its) = self.over.as_mut().and_then(Overlay::picking) {
            its.follows(|extension| {
                let page = shown
                    .of_extensions
                    .without_drawing(&GetExtension { extension });
                page.here()?.runs_on.clone()
            });
        }
        let list = shown.extensions.without_drawing(&GetExtensions {});
        let page = extension.map(|extension| {
            let page = GetExtension { extension };
            shown.of_extensions.without_drawing(&page).is()
        });
        let fresh: Vec<_> = [list.is()].into_iter().chain(page).collect();
        self.fields.extensions.follow(&fresh);
        self.follow_notifications(cx);
    }

    pub fn activity_shown(&self) -> Shows<Activity> {
        let shown = self.fields.shown.activity.as_ref();
        shown.map_or(Shows::NotYet { is_slow: false }, LiveQuery::now)
    }

    pub(super) fn usage_kept(&self) -> Shows<UsageKept> {
        self.fields.shown.usage.now(&EachDayKept)
    }

    pub(super) fn load_of(&self, device: DeviceId) -> Shows<LoadReport> {
        self.fields.shown.loads.now(&GetLoad {
            device,
            knows_spaces: true,
            knows_chats: true,
        })
    }

    pub(super) fn archived_shown(&self) -> Shows<ArchivedThreads> {
        let shown = self.fields.shown.archived.as_ref();
        shown.map_or(Shows::NotYet { is_slow: false }, LiveQuery::now)
    }

    pub(super) fn load_is_old(&self) {
        self.fields.shown.loads.are_old();
        if let Some(shown) = &self.fields.shown.archived {
            shown.is_old();
        }
    }

    pub(super) fn guide_of(&self, project: ProjectId) -> Shows<ProjectGuide> {
        self.fields.shown.guides.now(&GetProjectGuide { project })
    }

    pub fn models_of(&self, key: KeyId) -> Shows<KeysModels> {
        let agent = self.lists_models_for();
        self.fields.shown.models.now(&GetKeysModels { key, agent })
    }

    pub(super) fn credit_says(&self, key: KeyId, cx: &App) -> Option<String> {
        let left = self.fields.shown.credit.now(&GetKeysCredit { key });
        provider_keys::credit_says(&self.hub.read(cx).index.state, key, &left)
    }

    pub(super) fn credit_of(&self, key: KeyId) -> Option<String> {
        let left = self.fields.shown.credit.now(&GetKeysCredit { key });
        Some(provider_keys::credit((**left.here()?)?))
    }

    pub(super) fn offers(&self) -> Shows<Offers> {
        let used_in = self.fields.connectors.adds_to.clone();
        self.fields.shown.offers.now(&OffersFor(used_in))
    }

    pub(super) fn page_of_connector(&self, connector: ToolOwner) -> Option<Arc<ConnectorPage>> {
        let shown = &self.fields.shown;
        let _ = shown.tools.now(&GetConnectorTools { connector });
        shown.pages.now(&GetConnector { connector }).here().cloned()
    }

    pub(super) fn asks_for_connector_again(&self) {
        self.fields.shown.pages.asks_again();
        self.fields.shown.tools.asks_again();
    }

    pub fn extensions(&self) -> Shows<ExtensionsView> {
        self.fields.shown.extensions.now(&GetExtensions {})
    }

    pub fn page_of_extension(&self, extension: ExtensionId) -> Shows<PageOfOne> {
        let page = GetExtension { extension };
        self.fields.shown.of_extensions.now(&page)
    }

    pub(super) fn follows_page_of(&self, extension: ExtensionId) -> Shows<PageOfOne> {
        let page = GetExtension { extension };
        self.fields.shown.of_extensions.without_drawing(&page)
    }
}
