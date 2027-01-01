mod graph_rows;

use super::{
    endpoint::endpoint,
    extensions::view_model::{Another, Button},
};
use crate::{build::hex, shared::State};
use graph_rows::with_rows_for_graphs;
use meh_proto::{
    compat_serde::lenient_de,
    extension::{
        API, ExtensionId, InstalledExtension, Named, Ours, PageId, PageOf as ManifestPageOf,
        ours_in,
    },
    id::{ArtifactId, ClickId, ProjectId, ThreadId},
    pr::PULL_REQUEST_PANEL,
    thread::ThreadTarget,
    ui::{Around, MEHS_PANELS, TERMINAL_PANEL, Tab, Tone, View, that_is_there},
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{collections::BTreeMap, sync::Arc};

const LONG: usize = 1024 * 1024;
const PANELS_IN_ORDER: [&str; 5] = [
    "changes",
    PULL_REQUEST_PANEL,
    TERMINAL_PANEL,
    "preview",
    "files",
];
const SHORT: usize = 16;
const MOST_OPENED: usize = 64;

pub fn place_among_panels(id: &str) -> usize {
    let mut all = PANELS_IN_ORDER.iter();
    all.position(|its| *its == id)
        .unwrap_or(PANELS_IN_ORDER.len())
}

pub fn mark_of(what: &impl Serialize) -> String {
    let said = json!(what).to_string();
    let mut mark = hex(Sha256::new().chain_update(said));
    mark.truncate(SHORT);
    mark
}

pub(super) fn if_there<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Vec<Place>>, D::Error> {
    lenient_de::those_known(from).map(Some)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Inside {
    Thread,
    Artifact,
    Project,
    Account,
    Settings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub extension: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageId>,
    #[serde(rename = "in")]
    pub inside: Inside,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    pub from: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opens: Vec<String>,
}

impl State {
    fn answers_in(
        &self,
        id: &str,
        (kept, ours): (&InstalledExtension, &Ours),
        inside: Inside,
        page: Option<PageId>,
    ) -> String {
        let its = id.parse::<ExtensionId>().ok();
        let sign_in = its.and_then(|id| self.drawn_for(id));
        let to = its.and_then(|id| self.destinations.get(&id));
        let to = to.map(|to| (to.since_ms, &to.label, &to.value));
        let options = its
            .and_then(|id| self.options_on.get(&id))
            .filter(|its| !its.is_empty());
        let it = (id, &kept.installation, kept.on_since_ms, &kept.mark);
        if inside == Inside::Artifact
            && let Some(signed_in) = its.and_then(|id| self.is_signed_in_to_resource(id))
        {
            return mark_of(&(it, sign_in, signed_in, page, options));
        }
        match (inside, page, options) {
            (Inside::Thread, None, None) if !ours.resources.is_empty() => mark_of(&(it, sign_in)),
            (Inside::Thread, None, Some(options)) if !ours.resources.is_empty() => {
                mark_of(&(it, sign_in, options))
            }
            (Inside::Thread | Inside::Artifact | Inside::Project, None, None) => mark_of(&it),
            (Inside::Account | Inside::Settings, None, None) => mark_of(&(it, sign_in, to)),
            (Inside::Thread | Inside::Artifact | Inside::Project, Some(page), None) => {
                mark_of(&(it, page))
            }
            (Inside::Account | Inside::Settings, Some(page), None) => {
                mark_of(&(it, sign_in, to, page))
            }
            (Inside::Thread | Inside::Artifact | Inside::Project, None, Some(options)) => {
                mark_of(&(it, options))
            }
            (Inside::Account | Inside::Settings, None, Some(options)) => {
                mark_of(&(it, sign_in, to, options))
            }
            (Inside::Thread | Inside::Artifact | Inside::Project, Some(page), Some(options)) => {
                mark_of(&(it, page, options))
            }
            (Inside::Account | Inside::Settings, Some(page), Some(options)) => {
                mark_of(&(it, sign_in, to, page, options))
            }
        }
    }

    pub fn who_answers(&self, id: &str, inside: Inside, page: Option<PageId>) -> Option<String> {
        let mut all = self.views(&BTreeMap::new()).into_iter();
        let its = all.find(|its| its.extension == id && its.inside == inside && its.page == page);
        its.map(|its| its.from)
    }

    pub fn panel_resources(
        &self,
        id: &str,
        target: ThreadTarget,
    ) -> Option<BTreeMap<String, String>> {
        let kept = self.extensions.get(id);
        let ours = kept.and_then(|kept| ours_in(&kept.manifest).ok());
        let Some(ours) = ours.filter(|ours| !ours.resources.is_empty()) else {
            return Some(BTreeMap::new());
        };
        let is_signed_in = self.drawn_for(id.parse().ok()?).is_some();
        if !is_signed_in || !self.uses(target, id) {
            return None;
        }
        let repository = self.github_repository_for(target, Some(id))?;
        ours.resources.for_repository(&repository)
    }

    pub fn shows_only_changes(&self, id: &str) -> bool {
        self.about(id).is_some_and(|its| its.shows_only_changes)
    }

    pub fn shows_panel_in(&self, id: &str, target: ThreadTarget) -> bool {
        if target.space().is_some() && self.shows_only_changes(id) {
            return false;
        }
        if self.extensions.contains_key(id) || self.extension_facts.is_none() {
            return self.panel_resources(id, target).is_some();
        }
        if !self.about(id).is_some_and(|its| its.has_panel_resources) {
            return true;
        }
        let is_signed_in = id.parse().ok().and_then(|id| self.drawn_for(id)).is_some();
        is_signed_in
            && self.uses(target, id)
            && self
                .github_repository_for(target, Some(id))
                .is_some_and(|repo| meh_proto::extension::Resources::is_valid_repository(&repo))
    }

    pub fn views(&self, drawings: &BTreeMap<String, String>) -> Vec<Place> {
        let on = self.extensions.iter().filter(|(id, _)| self.shows(id));
        let known = on.filter_map(|(id, kept)| {
            let ours = ours_in(&kept.manifest).ok();
            Some((id, kept, ours.filter(|ours| ours.api <= API)?))
        });
        let mut known: Vec<_> = known.collect();
        known.sort_by_key(|(id, ..)| place_among_panels(id));
        let places = known.iter().flat_map(|(id, kept, ours)| {
            let itself = (
                self.extension_name(id),
                kept.icon().unwrap_or_default().to_owned(),
            );
            let all = places_of(ours, itself).into_iter();
            all.map(|(inside, page, name, icon)| Place {
                extension: (*id).clone(),
                page,
                inside,
                picture: drawings.get(&icon).cloned(),
                name,
                icon,
                from: self.answers_in(id, (kept, ours), inside, page),
                opens: match (inside, &ours.panel) {
                    (Inside::Thread, Some(panel)) => panel.opens.iter().cloned().collect(),
                    _ => vec![],
                },
            })
        });
        places.collect()
    }
}

type Called = (String, String);

fn places_of(ours: &Ours, itself: Called) -> Vec<(Inside, Option<PageId>, String, String)> {
    let named = |its: &Named| (its.name.clone(), its.icon.clone());
    let mut all = vec![];
    if let Some(panel) = ours.panel.as_ref() {
        let (name, icon) = named(&panel.named);
        all.push((Inside::Thread, None, name, icon));
    }
    if let Some(artifact) = ours.artifact.as_ref() {
        let (name, icon) = named(&artifact.named);
        all.push((Inside::Artifact, None, name, icon));
    }
    for (page_id, page) in ours.all_pages() {
        let inside = match page.of {
            ManifestPageOf::Project => Inside::Project,
            ManifestPageOf::Account => Inside::Account,
        };
        let (name, icon) = named(&page.named);
        all.push((inside, page_id, name, icon));
    }
    if ours.settings.is_some() {
        all.push((Inside::Settings, None, itself.0, itself.1));
    }
    all
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GetPanels {
    pub thread: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<String>,
}

endpoint!(GetPanels: GET "/v2/threads/{thread}/tabs" (thread), Read => Panels);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteOpened {
    pub panel: String,
}

endpoint!(NoteOpened: PUT "/v2/panels/{panel}/opened" (panel), Operate => ());

impl NoteOpened {
    pub fn is_newest_in(&self, opened: &mut Vec<String>) -> bool {
        let is_a_panel =
            MEHS_PANELS.contains(&self.panel.as_str()) || self.panel.parse::<ExtensionId>().is_ok();
        if !is_a_panel || opened.first() == Some(&self.panel) {
            return false;
        }
        opened.retain(|its| *its != self.panel);
        opened.insert(0, self.panel.clone());
        opened.truncate(MOST_OPENED);
        true
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panels {
    #[serde(deserialize_with = "lenient_de::those_known")]
    pub tabs: Vec<Tab>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_away: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tried: Option<BeingTried>,
    pub as_of: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BeingTried {
    pub extension: String,
    #[serde(default)]
    pub since: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is: Option<InstalledExtension>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<TriedTab>,
    #[serde(default)]
    pub icon_of_screens: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lets_run: Option<Button>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<Button>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriedTab {
    pub name: String,
    pub icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opens: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeepTried {
    pub thread: ThreadId,
    pub mark: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agrees_to: Option<String>,
}

endpoint!(
    KeepTried: POST "/v2/threads/{thread}/trial/keep" (thread), Admin => Option<Another>
);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LookAtPanel {
    pub thread: ThreadId,
    pub panel: String,
    #[serde(
        default,
        deserialize_with = "that_is_there",
        skip_serializing_if = "Option::is_none"
    )]
    pub at: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_hash: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_prompt: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_copy: bool,
}

endpoint!(
    LookAtPanel: POST "/v2/threads/{thread}/panels/{panel}/look" (thread, panel), Read => Looked {
        const MOST: usize = LONG;
    }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "in", rename_all = "snake_case")]
pub enum PageOf {
    Project { project: ProjectId },
    Account,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LookAtPage {
    pub extension: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageId>,
    pub of: PageOf,
    #[serde(
        default,
        deserialize_with = "that_is_there",
        skip_serializing_if = "Option::is_none"
    )]
    pub at: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_hash: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_prompt: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_destination: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_copy: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub reload: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

endpoint!(
    LookAtPage: POST "/v2/extensions/{extension}/page/look" (extension), Read => Looked {
        const MOST: usize = LONG;
    }
);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LookAtSettings {
    pub extension: ExtensionId,
    #[serde(
        default,
        deserialize_with = "that_is_there",
        skip_serializing_if = "Option::is_none"
    )]
    pub at: Option<Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_copy: bool,
}

endpoint!(
    LookAtSettings: POST "/v2/extensions/{extension}/settings/look" (extension), Admin => Looked {
        const MOST: usize = LONG;
    }
);

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GetArtifactGlances {
    pub artifact: ArtifactId,
}

endpoint!(
    GetArtifactGlances: GET "/v2/artifacts/{artifact}/glances" (artifact), Read => ArtifactGlances
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactGlances {
    pub items: Vec<ArtifactGlanceItem>,
    pub as_of: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactGlanceItem {
    pub extension: String,
    pub name: String,
    pub icon: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub says: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LookAtArtifact {
    pub artifact: ArtifactId,
    pub extension: String,
    #[serde(
        default,
        deserialize_with = "that_is_there",
        skip_serializing_if = "Option::is_none"
    )]
    pub at: Option<Value>,
}

endpoint!(
    LookAtArtifact: POST "/v2/artifacts/{artifact}/views/{extension}/look" (artifact, extension), Read => Looked {
        const MOST: usize = LONG;
    }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClickInArtifact {
    pub artifact: ArtifactId,
    pub extension: String,
    pub click: ClickId,
    pub from: String,
    pub action: Value,
    #[serde(
        default,
        deserialize_with = "that_is_there",
        skip_serializing_if = "Option::is_none"
    )]
    pub at: Option<Value>,
    #[serde(default = "is_a_click", skip_serializing_if = "Clone::clone")]
    pub user_activation: bool,
}

endpoint!(
    ClickInArtifact: POST "/v2/artifacts/{artifact}/views/{extension}/click" (artifact, extension), Operate => Clicked {
        const MOST: usize = LONG;
    }
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Looked {
    #[serde(flatten)]
    pub is: Saw,
    #[serde(flatten)]
    pub around: Around,
    pub from: String,
    pub as_of: String,
    #[serde(
        default,
        deserialize_with = "if_supported",
        skip_serializing_if = "Option::is_none"
    )]
    pub page: Option<Box<HtmlPage>>,
}

fn if_supported<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Box<HtmlPage>>, D::Error> {
    let page: Option<Box<HtmlPage>> = meh_proto::compat_serde::if_known(from)?;
    Ok(page.filter(|page| page.api <= API))
}

fn without_graphs<'de, D: Deserializer<'de>>(from: D) -> Result<Box<View>, D::Error> {
    View::deserialize(from).map(|view| Box::new(with_rows_for_graphs(view)))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HtmlPage {
    pub api: u32,
    pub hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<PageFiles>,
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageFiles {
    pub html: Arc<str>,
    pub code: Arc<str>,
}

impl PageFiles {
    pub fn hash(&self, api: u32) -> String {
        let all = Sha256::new().chain_update(json!([api, self.html, self.code]).to_string());
        hex(all)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "in", rename_all = "snake_case")]
pub enum PageScope {
    Thread { thread: ThreadId },
    Project { project: ProjectId },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadThreadDetails {
    pub extension: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageId>,
    pub thread: ThreadId,
    pub scope: PageScope,
    pub from: String,
}

endpoint!(
    ReadThreadDetails: POST "/v2/extensions/{extension}/page/threads/{thread}/details" (extension, thread),
    Read => Value
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Saw {
    View(#[serde(deserialize_with = "without_graphs")] Box<View>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClickInPanel {
    pub thread: ThreadId,
    pub panel: String,
    pub click: ClickId,
    pub from: String,
    pub action: Value,
    #[serde(
        default,
        deserialize_with = "that_is_there",
        skip_serializing_if = "Option::is_none"
    )]
    pub at: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_hash: Option<String>,
    #[serde(default = "is_a_click", skip_serializing_if = "Clone::clone")]
    pub user_activation: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_prompt: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_copy: bool,
}

fn is_a_click() -> bool {
    true
}

endpoint!(
    ClickInPanel: POST "/v2/threads/{thread}/panels/{panel}/click" (thread, panel), Operate => Clicked {
        const MOST: usize = LONG;
    }
);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsIn {
    #[serde(rename = "general")]
    Export,
    #[default]
    Its,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClickInSettings {
    pub extension: ExtensionId,
    #[serde(default, rename = "in")]
    pub inside: SettingsIn,
    pub click: ClickId,
    pub from: String,
    pub action: Value,
    #[serde(
        default,
        deserialize_with = "that_is_there",
        skip_serializing_if = "Option::is_none"
    )]
    pub at: Option<Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_copy: bool,
}

endpoint!(
    ClickInSettings: POST "/v2/extensions/{extension}/settings/click" (extension), Admin => Clicked {
        const MOST: usize = LONG;
    }
);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clicked {
    #[serde(flatten)]
    pub did: Did,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<Looked>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "did", rename_all = "snake_case")]
pub enum Did {
    Done {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<String>"))]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        says: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        copy: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional))]
        but: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
        nothing: bool,
    },
    Refused {
        why: String,
    },
    Changed,
    MayHaveWorked {
        why: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ActionResult {
    Done {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<String>"))]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
        no_effect: bool,
    },
    Changed,
    Refused {
        reason: String,
    },
    Unknown {
        reason: String,
    },
}

impl From<&Did> for ActionResult {
    fn from(did: &Did) -> Self {
        match did.clone() {
            Did::Done {
                thread, nothing, ..
            } => Self::Done {
                thread,
                no_effect: nothing,
            },
            Did::Changed => Self::Changed,
            Did::Refused { why } => Self::Refused { reason: why },
            Did::MayHaveWorked { why } => Self::Unknown { reason: why },
        }
    }
}

impl Did {
    pub const DONE: Self = Self::Done {
        thread: None,
        says: None,
        copy: None,
        but: None,
        nothing: false,
    };

    pub const DID_NOTHING: Self = Self::Done {
        thread: None,
        says: None,
        copy: None,
        but: None,
        nothing: true,
    };
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitForViews {
    pub views: Vec<OnScreen>,
}

impl WaitForViews {
    pub const MOST_AT_ONCE: usize = 16;
}

endpoint!(WaitForViews: POST "/v2/views/wait" (), Read => Vec<usize> {
    const MOST: usize = LONG;
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnScreen {
    #[serde(flatten)]
    pub what: What,
    pub as_of: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum What {
    Panel(LookAtPanel),
    Page(LookAtPage),
    Panels(GetPanels),
    Artifact(LookAtArtifact),
    ArtifactGlances(GetArtifactGlances),
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::Package;

    fn state(all: &[(&str, Value)]) -> State {
        let mut state = State::default();
        for (id, ours) in all {
            let name = id.trim_start_matches("own:");
            let manifest = json!({"name": name, "extensions": {"tools.meh": ours}});
            let kept = InstalledExtension::without_files(&Package::new(manifest.to_string(), ""));
            state.extensions.insert((*id).to_owned(), kept);
        }
        state
    }

    fn shown(state: &State) -> Vec<(String, Inside, String)> {
        let all = state.views(&BTreeMap::new()).into_iter();
        all.map(|it| (it.extension, it.inside, it.name)).collect()
    }

    #[test]
    fn each_place_has_its_own_name_and_whats_off_or_too_new_has_none() {
        let sentry = json!({
            "api": 11, "name": "Sentry", "icon": "sentry", "settings": {},
            "page": {"name": "Over time", "icon": "chart-line", "of": "account"},
        });
        let panel = |name| json!({"api": 11, "panel": {"name": name, "icon": "box"}});
        let mut state = state(&[
            ("files", panel("Files")),
            ("changes", panel("Changes")),
            (
                "own:toy",
                json!({"api": API + 1, "panel": {"name": "Toy", "icon": "box"}}),
            ),
            ("own:off", panel("Off")),
            ("sentry", sentry),
        ]);
        state.extensions_off.insert("own:off".to_owned());
        let place = |id: &str, inside, name: &str| (id.to_owned(), inside, name.to_owned());
        let expected = [
            place("changes", Inside::Thread, "Changes"),
            place("files", Inside::Thread, "Files"),
            place("sentry", Inside::Account, "Over time"),
            place("sentry", Inside::Settings, "Sentry"),
        ];
        assert_eq!(shown(&state), expected);
    }

    #[test]
    fn a_place_never_says_what_an_older_app_would_hide_it_for() {
        let toy = json!({
            "api": 11, "page": {"name": "Toy"},
            "panel": {"name": "Toy", "icon": "box", "draws": ["graph"]},
        });
        let all = state(&[("own:toy", toy)]).views(&BTreeMap::new());
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|it| json!(it).get("draws").is_none()));
        let older: Place = serde_json::from_value(json!({
            "extension": "graph", "in": "thread", "name": "Graph", "from": "a", "draws": ["graph"],
        }))
        .unwrap();
        assert_eq!(older.extension, "graph");
    }

    #[test]
    fn a_page_from_a_newer_meh_leaves_the_view_that_says_so() {
        let looked =
            json!({"view": {"view": "nothing", "title": "Update"}, "from": "a", "as_of": "b"});
        let mut newer = looked.clone();
        newer["page"] = json!({"wasm": "AGFzbQ"});
        let of_an_api = |api: u32| {
            let mut its = looked.clone();
            its["page"] = json!({"api": api, "hash": "a", "data": null});
            its
        };
        let is_there = |says: Value| {
            let read: Looked = serde_json::from_value(says).unwrap();
            assert!(matches!(read.is, Saw::View(_)));
            read.page.is_some()
        };
        assert!(is_there(of_an_api(API)));
        assert!(!is_there(of_an_api(API + 1)) && !is_there(newer) && !is_there(looked));
    }

    #[test]
    fn a_graph_of_an_older_extension_is_rows_wherever_an_answer_is_read() {
        let looked = json!({"view": {"view": "graph", "boxes": [{"title": "Cart page"}]},
            "from": "a", "as_of": "b"});
        let clicked = json!({"did": "changed", "now": looked});
        let looked: Looked = serde_json::from_value(looked).unwrap();
        let clicked: Clicked = serde_json::from_value(clicked).unwrap();
        for looked in [looked, clicked.now.unwrap()] {
            let Saw::View(view) = looked.is else {
                panic!("{looked:?}")
            };
            assert!(matches!(*view, View::Rows { .. }), "{view:?}");
        }
    }

    #[test]
    fn who_answers_is_another_one_after_an_update_and_a_new_installation() {
        let mut state = state(&[(
            "own:toy",
            json!({"api": 11, "panel": {"name": "Toy", "icon": "box"}}),
        )]);
        let from = |state: &State| state.views(&BTreeMap::new())[0].from.clone();
        let mut had = vec![from(&state)];
        let changes: [fn(&mut InstalledExtension); 3] = [
            |kept| kept.mark.push('2'),
            |kept| kept.installation = Some("other".to_owned()),
            |kept| kept.on_since_ms += 1,
        ];
        for change in changes {
            change(state.extensions.get_mut("own:toy").unwrap());
            let now = from(&state);
            assert!(!had.contains(&now));
            had.push(now);
        }
        assert_eq!(from(&state), had[3]);
    }

    #[test]
    fn where_threads_go_is_part_of_who_answers_in_an_account_and_nowhere_else() {
        let mut state = state(&[(
            "sentry",
            json!({
                "api": 11, "settings": {}, "panel": {"name": "Toy", "icon": "box"},
                "page": {"name": "Over time", "icon": "chart-line", "of": "account"},
            }),
        )]);
        let from = |state: &State, inside| state.who_answers("sentry", inside, None).unwrap();
        let before = state.clone();
        let to = json!({"label": "shop", "dsn": "https://a@sentry.io/1", "since_ms": 1});
        let to = serde_json::from_value(to).unwrap();
        state.destinations.insert("sentry".parse().unwrap(), to);
        for (inside, changes) in [
            (Inside::Thread, false),
            (Inside::Account, true),
            (Inside::Settings, true),
        ] {
            let has_changed = from(&state, inside) != from(&before, inside);
            assert_eq!(has_changed, changes, "{inside:?}");
        }
    }

    #[test]
    fn the_start_of_a_view_isnt_the_same_as_nothing() {
        let extension = "sentry".parse().unwrap();
        for at in [None, Some(Value::Null), Some(json!({"new": true}))] {
            let asked = LookAtSettings {
                extension,
                at,
                supports_copy: false,
            };
            let read = serde_json::from_value::<LookAtSettings>(json!(asked));
            assert_eq!(read.unwrap(), asked);
        }
    }

    #[test]
    fn an_answer_reads_as_it_was_said() {
        for is in [
            Saw::View(Box::new(View::nothing_since("Nothing", "Yet"))),
            Saw::Failed("It broke".to_owned()),
        ] {
            let now = Some(Looked {
                is,
                around: Around {
                    up: Some(json!({"file": "src"})),
                    ..Around::default()
                },
                from: "a".into(),
                as_of: "b".into(),
                page: None,
            });
            for did in [
                Did::DONE,
                Did::DID_NOTHING,
                Did::Changed,
                Did::MayHaveWorked { why: "Lost".into() },
            ] {
                let now = now.clone();
                let said = Clicked { did, now };
                let read = serde_json::from_value::<Clicked>(json!(said));
                assert_eq!(read.unwrap(), said);
            }
        }
    }

    #[test]
    fn what_was_opened_last_comes_first_and_is_there_once() {
        let mut opened = vec![];
        let mut opens = |panel: &str| {
            let panel = panel.to_owned();
            NoteOpened { panel }.is_newest_in(&mut opened)
        };
        assert!(opens(TERMINAL_PANEL) && opens("files") && opens("own:toy"));
        assert!(!opens("own:toy"), "it's the newest already");
        assert!(!opens("Not a panel") && !opens(""));
        assert!(opens(TERMINAL_PANEL));
        assert_eq!(opened, [TERMINAL_PANEL, "own:toy", "files"]);
        for at in 0..MOST_OPENED + 5 {
            let panel = format!("panel-{at}");
            assert!(NoteOpened { panel }.is_newest_in(&mut opened));
        }
        assert_eq!(opened.len(), MOST_OPENED);
    }
}
