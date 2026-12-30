use crate::pairing::DeviceKind;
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
    Manage,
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
    pub const CLIENT_SWITCHES: [Self; 3] = [Self::Operate, Self::Manage, Self::Admin];

    pub fn name(self) -> &'static str {
        self.into()
    }

    pub const fn effective(self) -> Self {
        match self {
            Self::App => Self::Admin,
            other => other,
        }
    }

    pub const fn is_for_a_device(self) -> bool {
        !matches!(self, Self::Ticket | Self::Anyone)
    }
}

impl DeviceKind {
    pub const fn is_client(self) -> bool {
        matches!(self, Self::App | Self::Phone | Self::Script)
    }

    pub fn default_scopes(self) -> &'static [Scope] {
        use Scope::{Admin, Manage, Operate, Read};
        match self {
            Self::App | Self::Script => &[Read, Operate, Manage, Admin],
            Self::Phone => &[Read, Operate, Manage],
            Self::Computer | Self::Unknown => &[],
        }
    }

    pub fn fixed_scopes(self) -> &'static [Scope] {
        use Scope::{Install, Member, Read, Work};
        match self {
            Self::App => &[Read, Install, Member],
            Self::Script | Self::Phone => &[Read, Member],
            Self::Computer => &[Work, Member],
            Self::Unknown => &[],
        }
    }

    pub fn default_may(self, scope: Scope) -> bool {
        let scope = scope.effective();
        self.fixed_scopes().contains(&scope) || self.default_scopes().contains(&scope)
    }

    pub fn scopes(self) -> &'static [Scope] {
        use Scope::{Admin, Install, Manage, Member, Operate, Read, Work};
        match self {
            Self::App => &[Read, Operate, Manage, Admin, Install, Member],
            Self::Script | Self::Phone => &[Read, Operate, Manage, Admin, Member],
            Self::Computer => &[Work, Member],
            Self::Unknown => &[],
        }
    }
}
