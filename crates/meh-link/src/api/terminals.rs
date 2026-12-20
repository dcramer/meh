use super::endpoint::{Live, endpoint};
use crate::pairing::Bytes;
use meh_proto::id::DeviceId;
use serde::{Deserialize, Serialize};

const LONG: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowTerminal {
    pub device: DeviceId,
    pub terminal: String,
    #[serde(default)]
    pub after: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "terminal", rename_all = "snake_case")]
pub enum TerminalNews {
    Output {
        at: u64,
        bytes: Bytes,
        #[serde(default)]
        so_far: bool,
    },
    Offline,
    Closed,
}

endpoint!(
    FollowTerminal: GET "/v2/devices/{device}/terminals/{terminal}" (device, terminal),
    Admin => Live<TerminalNews>
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeInTerminal {
    pub device: DeviceId,
    pub terminal: String,
    pub bytes: Bytes,
}

endpoint!(
    TypeInTerminal: POST "/v2/devices/{device}/terminals/{terminal}/input" (device, terminal),
    Admin => () {
        const MOST: usize = LONG;
    }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResizeTerminal {
    pub device: DeviceId,
    pub terminal: String,
    pub rows: u16,
    pub columns: u16,
}

endpoint!(
    ResizeTerminal: PUT "/v2/devices/{device}/terminals/{terminal}/size" (device, terminal),
    Admin => ()
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseTerminal {
    pub device: DeviceId,
    pub terminal: String,
}

endpoint!(
    CloseTerminal: DELETE "/v2/devices/{device}/terminals/{terminal}" (device, terminal),
    Admin => ()
);
