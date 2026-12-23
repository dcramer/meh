use super::{
    Api, Download, Packed, Provider, command::are_downloads, is_name, program::is_exact_version,
};
use crate::profile::{Harness, Ways};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub const PROTOCOL: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    #[serde(default)]
    in_meh: Option<String>,
    speaks: BTreeSet<Api>,
    #[serde(default)]
    pub makers: BTreeSet<String>,
    #[serde(default)]
    protocol: Option<u32>,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub get: BTreeMap<String, Download>,
}

impl Agent {
    pub fn harness(&self, id: &str) -> Option<Harness> {
        match &self.in_meh {
            Some(slug) => Harness::IN_MEH.into_iter().find(|of| of.slug() == slug),
            None => Harness::added(id),
        }
    }

    pub fn ways(&self) -> Ways {
        let in_meh = self.in_meh.as_ref();
        let of = in_meh.and_then(|slug| Harness::IN_MEH.into_iter().find(|of| of.slug() == slug));
        of.and_then(Ways::as_built).unwrap_or_default()
    }

    pub fn has_an_adapter(&self) -> bool {
        self.in_meh.is_none()
    }

    pub fn speaks(&self, api: Api) -> bool {
        self.speaks.contains(&api)
    }

    pub(super) fn all_it_speaks(&self) -> impl Iterator<Item = Api> {
        self.speaks.iter().copied()
    }

    pub fn speaks_with(&self, provider: &Provider) -> bool {
        let mut all = self.speaks.iter();
        all.any(|api| provider.apis.contains_key(api))
    }

    pub fn runs(&self, apis: &BTreeSet<Api>, maker: Option<&str>) -> bool {
        let is_its = |maker| self.makers.contains(maker);
        !self.speaks.is_disjoint(apis) && (self.makers.is_empty() || maker.is_some_and(is_its))
    }

    pub(super) fn is_all_known(&self) -> Result<(), String> {
        let has_a_program = !self.version.is_empty() || !self.get.is_empty();
        if let Some(slug) = &self.in_meh {
            let brings_its_own = self.protocol.is_some() || !self.command.is_empty();
            return match self.harness(slug) {
                Some(_) if !brings_its_own && !has_a_program => Ok(()),
                Some(_) => Err("one that's in meh brings no program".to_owned()),
                None => Err("this meh has no such agent".to_owned()),
            };
        }
        match self.protocol {
            Some(PROTOCOL) => {}
            Some(newer) => return Err(format!("protocol {newer} needs another meh")),
            None => return Err(format!("protocol says which one it speaks, {PROTOCOL}")),
        }
        if self.speaks.is_empty() {
            return Err("speaks says which kinds of API it can use".to_owned());
        }
        if self.command.is_empty() {
            return Err("command says how its adapter starts".to_owned());
        }
        if !is_exact_version(&self.version) {
            return Err("version needs an exact one, such as 1.2.3".to_owned());
        }
        are_downloads(&self.get)?;
        let is_whole = |its: &Download| matches!(its.packed(), Some(Packed::TarGz(_)));
        match self.get.values().all(is_whole) {
            true => Ok(()),
            false => Err("get needs a .tar.gz, with file for its program".to_owned()),
        }
    }
}

pub(crate) fn may_be_an_agents(id: &str) -> bool {
    is_name(super::name_of(id))
}
