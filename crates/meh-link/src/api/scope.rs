use serde::{Deserialize, Serialize};

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    strum::IntoStaticStr,
    strum::VariantArray,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Scope {
    Read,
    Operate,
    Profiles,
    Admin,
    Work,
    App,
    Install,
    Member,
    Ticket,
    Anyone,
}

impl Scope {
    pub const ALL: &[Self] = <Self as strum::VariantArray>::VARIANTS;

    pub fn name(self) -> &'static str {
        self.into()
    }

    pub const fn is_for_a_device(self) -> bool {
        !matches!(self, Self::Ticket | Self::Anyone)
    }
}
