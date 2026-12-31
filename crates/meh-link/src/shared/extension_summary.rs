#[cfg(test)]
mod tests;

use super::State;
use crate::{
    agent_copy::{AgentCopy, shown_with},
    api::ICON_OF_SCREENS,
};
use meh_proto::{
    compat_serde::lenient_de,
    extension::{
        API, Agent, ExtensionId, InstalledExtension, Needs, Ours, PageId, Provider,
        is_experimental, name_of, ours_in,
    },
    profile::{AuthMethods, Harness},
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtensionSummary {
    pub name: String,
    pub icon: Option<String>,
    pub is_experimental: bool,
    pub is_known: bool,
    pub installation: Option<String>,
    pub on_since_ms: u64,
    #[serde(deserialize_with = "lenient_de::if_known")]
    pub agent: Option<AgentSummary>,
    pub provider: Option<ProviderSummary>,
    pub tools: Option<Tools>,
    pub account: Option<AccountSummary>,
    pub signs_in: Option<SignInInfo>,
    pub commands: BTreeSet<String>,
    pub runs_on_devices: bool,
    pub has_to_be_checked: bool,
    #[serde(deserialize_with = "lenient_de::if_known")]
    pub needs: Option<Needs>,
    pub may_export: bool,
    pub opens: Option<String>,
    pub icon_of_screens: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub pages: BTreeSet<PageId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_panel_resources: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shows_only_changes: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentSummary {
    pub is: Harness,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub ways: AuthMethods,
    #[serde(default)]
    pub words: AgentCopy,
    #[serde(default)]
    pub makers: BTreeSet<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSummary {
    pub name: String,
    pub icon: Option<String>,
    #[serde(deserialize_with = "lenient_de::those_known")]
    pub agents: Vec<Harness>,
    pub tells_credit: bool,
    pub add_credit: Option<String>,
    pub has_limits: bool,
    #[serde(default)]
    pub has_oauth: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_browser_sign_in: bool,
    #[serde(default = "default_true")]
    pub allows_key: bool,
}

impl Default for ProviderSummary {
    fn default() -> Self {
        Self {
            name: String::new(),
            icon: None,
            agents: Vec::new(),
            tells_credit: false,
            add_credit: None,
            has_limits: false,
            has_oauth: false,
            has_browser_sign_in: false,
            allows_key: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tools {
    pub host: Option<String>,
    pub runs_a_program: bool,
    pub needs_account: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountSummary {
    pub at: String,
    pub can_sign_in: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignInInfo {
    pub url: String,
    pub is_needed: bool,
}

pub(super) fn said<'de, D: Deserializer<'de>>(
    from: D,
) -> Result<Option<BTreeMap<String, ExtensionSummary>>, D::Error> {
    let all: BTreeMap<String, ExtensionSummary> = lenient_de::known(from)?;
    for its in all.values().filter_map(|its| its.agent.as_ref()) {
        Harness::is_called(its.is.slug(), &its.name);
    }
    Ok(Some(all))
}

impl ExtensionSummary {
    fn of(state: &State, id: &str, kept: &InstalledExtension) -> Self {
        let ours = ours_in(&kept.manifest).ok();
        let ours = ours.as_ref();
        let account = ours.and_then(|ours| ours.account.as_ref());
        let service = kept.service.as_ref();
        let needs_account = kept.needs_its_account();
        let is_used =
            ours.is_some_and(|ours| ours.reads_its_account() || !ours.commands.is_empty());
        let signs_in = match (service, account) {
            (Some(service), account) => Some(SignInInfo {
                url: service.url.clone(),
                is_needed: account.is_some() && is_used || needs_account,
            }),
            (None, Some(account)) => Some(SignInInfo {
                url: format!("https://{}", account.signs_in_at()),
                is_needed: true,
            }),
            (None, None) => None,
        };
        let agent = ours.and_then(|ours| ours.agent.as_ref());
        let provider = ours.and_then(|ours| ours.provider.as_ref());
        let panel = ours.and_then(|ours| ours.panel.as_ref());
        Self {
            name: kept.name().unwrap_or_else(|| name_of(id).to_owned()),
            icon: kept.icon(),
            is_experimental: is_experimental(&kept.manifest),
            is_known: ours.is_some_and(|ours| ours.api <= API),
            installation: kept.installation.clone(),
            on_since_ms: kept.on_since_ms,
            agent: agent
                .and_then(|agent| Some(AgentSummary::of(state, agent.harness(id)?, agent)))
                .or_else(|| AgentSummary::as_built(state, in_meh(id)?)),
            provider: ProviderSummary::of(state, id, kept, provider),
            tools: kept.brings_tools().then(|| Tools {
                host: service.map(|service| service.host().to_owned()),
                runs_a_program: kept.runs_a_program(),
                needs_account,
            }),
            account: account.map(|account| AccountSummary {
                at: account.signs_in_at().to_owned(),
                can_sign_in: account.can_sign_in(),
            }),
            signs_in,
            commands: ours
                .map(|ours| ours.commands.keys().cloned().collect())
                .unwrap_or_default(),
            runs_on_devices: kept.runs_a_program() || agent.is_some(),
            has_to_be_checked: ours.is_none_or(|ours| ours.server.has_to_be_checked()),
            needs: ours.and_then(|ours| ours.server.platform),
            may_export: ours.is_some_and(Ours::exports_threads),
            opens: panel.and_then(|panel| panel.opens.clone()),
            icon_of_screens: kept.icon_of_screens(),
            pages: ours
                .map(|ours| ours.pages.keys().copied().collect())
                .unwrap_or_default(),
            has_panel_resources: ours.is_some_and(|ours| !ours.resources.is_empty()),
            shows_only_changes: ours
                .is_some_and(|ours| ours.scopes.changes && !ours.scopes.read.is_any()),
        }
    }

    pub fn starts_off_in_groups(&self) -> bool {
        self.tools.is_none() && !self.commands.is_empty()
    }

    pub fn is_used_in_projects(&self) -> bool {
        self.tools.is_some() || !self.commands.is_empty()
    }
}

fn in_meh(id: &str) -> Option<Harness> {
    Harness::IN_MEH.into_iter().find(|of| of.slug() == id)
}

fn that_speak_with(state: &State, provider: &Provider) -> Vec<Harness> {
    let said = state.extensions.iter().filter_map(|(id, kept)| {
        let agent = ours_in(&kept.manifest).ok()?.agent?;
        Some((agent.harness(id)?, agent))
    });
    let said: Vec<_> = said.collect();
    let is_said = |of: &Harness| said.iter().any(|(its, _)| its == of);
    let as_built = Harness::IN_MEH.into_iter().filter(|of| !is_said(of));
    let as_built = as_built.filter_map(|of| Some((of, Agent::built_in(of)?)));
    let all = said.iter().map(|(of, agent)| (*of, agent)).chain(as_built);
    let all = all.filter(|(_, agent)| agent.speaks_with(provider));
    all.map(|(of, _)| of).collect()
}

impl ProviderSummary {
    fn of(
        state: &State,
        id: &str,
        kept: &InstalledExtension,
        says: Option<&Provider>,
    ) -> Option<Self> {
        let (name, icon) = (kept.provider_name(), kept.provider_icon());
        let has_its_own = name != kept.name() || icon != kept.icon();
        (says.is_some() || has_its_own).then(|| Self {
            name: name.unwrap_or_else(|| name_of(id).to_owned()),
            icon,
            agents: says.map_or_else(Vec::new, |its| that_speak_with(state, its)),
            tells_credit: says.is_some_and(|its| its.credit.is_some() || its.add_credit.is_some()),
            add_credit: says.and_then(|its| its.add_credit.clone()),
            has_limits: says.is_some_and(|its| its.limits.is_some()),
            has_oauth: says.is_some_and(|its| its.has_oauth() && !its.has_browser_sign_in()),
            has_browser_sign_in: says.is_some_and(Provider::has_browser_sign_in),
            allows_key: says.is_none_or(Provider::allows_key),
        })
    }
}

impl AgentSummary {
    fn of(state: &State, is: Harness, agent: &Agent) -> Self {
        let ways = agent.ways();
        Self {
            is,
            name: is.name().to_owned(),
            words: shown_with(state, is, ways.site.clone()),
            ways,
            makers: agent.makers.clone(),
        }
    }

    fn as_built(state: &State, is: Harness) -> Option<Self> {
        Some(Self::of(state, is, Agent::built_in(is)?))
    }

    fn unknown(is: Harness) -> Self {
        Self {
            is,
            name: is.name().to_owned(),
            ways: AuthMethods::default(),
            words: AgentCopy::default(),
            makers: BTreeSet::new(),
        }
    }
}

impl State {
    pub fn about(&self, id: &str) -> Option<Cow<'_, ExtensionSummary>> {
        match &self.extension_facts {
            Some(all) => all.get(id).map(Cow::Borrowed),
            None => {
                let kept = self.extensions.get(id)?;
                Some(Cow::Owned(ExtensionSummary::of(self, id, kept)))
            }
        }
    }

    pub fn has_extension(&self, id: &str) -> bool {
        match &self.extension_facts {
            Some(all) => all.contains_key(id),
            None => self.extensions.contains_key(id),
        }
    }

    pub fn extension_ids(&self) -> impl Iterator<Item = &String> {
        let said = self.extension_facts.as_ref();
        let kept = said.is_none().then_some(&self.extensions);
        let said = said.into_iter().flat_map(BTreeMap::keys);
        said.chain(kept.into_iter().flat_map(BTreeMap::keys))
    }

    pub fn about_each(&self) -> impl Iterator<Item = (&String, Cow<'_, ExtensionSummary>)> {
        self.extension_ids()
            .filter_map(|id| Some((id, self.about(id)?)))
    }

    pub fn about_agent(&self, of: Harness) -> AgentSummary {
        let its = self.about(of.slug()).and_then(|its| its.agent.clone());
        let its = its.or_else(|| AgentSummary::as_built(self, of));
        its.unwrap_or_else(|| AgentSummary::unknown(of))
    }

    pub fn icon_of_screens(&self, by: &str) -> String {
        let its = self.about(by).and_then(|its| its.icon_of_screens.clone());
        its.unwrap_or_else(|| ICON_OF_SCREENS.to_owned())
    }

    #[must_use]
    pub fn with_facts(mut self) -> Self {
        if self.extension_facts.is_none() {
            let all = self.about_each();
            let all = all.map(|(id, its)| (id.clone(), its.into_owned()));
            self.extension_facts = Some(all.collect());
        }
        self
    }

    pub fn only_facts(&mut self) {
        *self = std::mem::take(self).with_facts();
        self.extensions.clear();
    }

    pub(crate) fn has_named_page(&self, id: &str, page: PageId) -> bool {
        match &self.extension_facts {
            Some(all) => all.get(id).is_some_and(|its| its.pages.contains(&page)),
            None => self
                .extensions
                .get(id)
                .and_then(|kept| ours_in(&kept.manifest).ok())
                .is_some_and(|ours| ours.pages.contains_key(&page)),
        }
    }

    pub(crate) fn installed_since(&self, id: &str) -> Option<(&Option<String>, u64)> {
        match &self.extension_facts {
            Some(all) => all.get(id).map(|its| (&its.installation, its.on_since_ms)),
            None => {
                let its = self.extensions.get(id)?;
                Some((&its.installation, its.on_since_ms))
            }
        }
    }

    pub(super) fn installed(&mut self, id: &str) -> Option<(&mut Option<String>, &mut u64)> {
        match &mut self.extension_facts {
            Some(all) => {
                let its = all.get_mut(id)?;
                Some((&mut its.installation, &mut its.on_since_ms))
            }
            None => {
                let its = self.extensions.get_mut(id)?;
                Some((&mut its.installation, &mut its.on_since_ms))
            }
        }
    }

    pub(crate) fn keep_extension(&mut self, id: &str, kept: InstalledExtension) {
        let its = self.extension_facts.is_some();
        let its = its.then(|| ExtensionSummary::of(self, id, &kept));
        match (&mut self.extension_facts, its) {
            (Some(all), Some(its)) => drop(all.insert(id.to_owned(), its)),
            _ => drop(self.extensions.insert(id.to_owned(), kept)),
        }
    }

    pub(super) fn drop_extension(&mut self, id: &str) -> bool {
        match &mut self.extension_facts {
            Some(all) => all.remove(id).is_some(),
            None => self.extensions.remove(id).is_some(),
        }
    }

    pub fn whose_command(&self, name: &str) -> Option<ExtensionId> {
        self.whose_commands().get(name)?.parse().ok()
    }

    pub(crate) fn whose_commands(&self) -> BTreeMap<String, &str> {
        let mut all: Vec<_> = self.about_each().collect();
        all.sort_by_key(|(id, its)| {
            let is_off = !self.has_on(id);
            let is_own = meh_proto::extension::is_own(id);
            (is_off, its.on_since_ms, is_own, *id)
        });
        let mut whose = BTreeMap::new();
        for (id, its) in &all {
            for name in &its.commands {
                whose.entry(name.clone()).or_insert(id.as_str());
            }
        }
        whose
    }
}
