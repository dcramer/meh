use super::endpoint::endpoint;
use crate::shared::{
    State,
    setting::{CantSet, Setting, has_room},
};
use meh_proto::extension::{self, Package};
use serde::{Deserialize, Serialize};

const AS_JSON_AT_MOST: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeepExtension {
    pub extension: String,
    pub package: Package,
}

endpoint!(KeepExtension: POST "/v2/extensions" (), Admin => () {
    const MOST: usize = AS_JSON_AT_MOST * Package::LARGEST + 16 * 1024;
});

impl Setting for KeepExtension {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        if !self.package.fits() {
            let most = Package::LARGEST / 1024;
            let why = format!("An extension can have {most} KB at most.");
            return Err(CantSet::because(why));
        }
        if !state.extensions.contains_key(&self.extension) {
            has_room(state.extensions.len(), "extensions")?;
        }
        let (id, package) = (self.extension.clone(), self.package.clone());
        state.extensions.insert(id, package);
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        let is_known = state.extensions.contains_key(&self.extension);
        let did = if is_known { "changed" } else { "added" };
        format!(
            "{did} the extension {}",
            extension::name_of(&self.extension)
        )
    }
}
