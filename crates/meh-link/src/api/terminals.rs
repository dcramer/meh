use super::{
    TerminalAction, WorkerCommand,
    endpoint::{BeforeV2, Live, endpoint},
    for_worker,
};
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
#[serde(tag = "terminal", rename_all = "snake_case", from = "EitherNews")]
pub enum TerminalNews {
    Output { at: u64, bytes: Bytes, so_far: bool },
    Offline,
    Closed,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Is {
    Output,
    Offline,
    Closed,
}

#[derive(Deserialize)]
struct EitherNews {
    terminal: Option<Is>,
    #[serde(default)]
    at: u64,
    #[serde(default)]
    bytes: Bytes,
    #[serde(default)]
    so_far: bool,
}

impl From<EitherNews> for TerminalNews {
    fn from(news: EitherNews) -> Self {
        let EitherNews {
            terminal,
            at,
            bytes,
            so_far,
        } = news;
        match terminal {
            Some(Is::Offline) => Self::Offline,
            Some(Is::Closed) => Self::Closed,
            None if bytes.0.is_empty() => Self::Closed,
            Some(Is::Output) | None => Self::Output { at, bytes, so_far },
        }
    }
}

endpoint!(
    FollowTerminal: GET "/v2/devices/{device}/terminals/{terminal}" (device, terminal),
    Admin => Live<TerminalNews> {
        fn before_v2(&self) -> Option<BeforeV2> {
            Some(BeforeV2::read_at(&format!("/v1/terminals/{}", self.terminal)))
        }
    }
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

        fn before_v2(&self) -> Option<BeforeV2> {
            let bytes = self.bytes.clone();
            told(self.device, &self.terminal, TerminalAction::Type { bytes })
        }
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
    Admin => () {
        fn before_v2(&self) -> Option<BeforeV2> {
            let (rows, columns) = (self.rows, self.columns);
            let resize = TerminalAction::Resize { rows, columns };
            told(self.device, &self.terminal, resize)
        }
    }
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseTerminal {
    pub device: DeviceId,
    pub terminal: String,
}

endpoint!(
    CloseTerminal: DELETE "/v2/devices/{device}/terminals/{terminal}" (device, terminal),
    Admin => () {
        fn before_v2(&self) -> Option<BeforeV2> {
            told(self.device, &self.terminal, TerminalAction::Close)
        }
    }
);

fn told(device: DeviceId, terminal: &str, action: TerminalAction) -> Option<BeforeV2> {
    let terminal = terminal.to_owned();
    let command: WorkerCommand = for_worker::Terminal { terminal, action }.into();
    Some(BeforeV2 {
        path: format!("/v1/workers/{device}"),
        body: serde_json::to_value(command).ok(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Endpoint as _;
    use serde_json::{Value, json};

    #[test]
    fn a_terminal_is_understood_now_and_from_before_v2() {
        let read = |said: Value| serde_json::from_value::<TerminalNews>(said).unwrap();
        let output = |so_far| {
            let (at, bytes) = (3, Bytes(b"hi".to_vec()));
            TerminalNews::Output { at, bytes, so_far }
        };
        for news in [output(true), TerminalNews::Offline, TerminalNews::Closed] {
            assert_eq!(read(json!(news)), news);
        }
        assert_eq!(read(json!({"at": 3, "bytes": "aGk="})), output(false));
        let closed = json!({"at": 3, "bytes": ""});
        assert_eq!(read(closed), TerminalNews::Closed);
    }

    #[test]
    fn a_gateway_before_v2_passes_it_on_to_the_device() {
        let device = DeviceId::made_at(1);
        let terminal = || "t1".to_owned();
        let resize = ResizeTerminal {
            device,
            terminal: terminal(),
            rows: 24,
            columns: 80,
        };
        let BeforeV2 { path, body } = resize.before_v2().unwrap();
        assert_eq!(path, format!("/v1/workers/{device}"));
        let known = json!({
            "do": "terminal", "terminal": "t1", "action": {"action": "resize", "rows": 24, "columns": 80},
        });
        assert_eq!(body, Some(known));
        let close = CloseTerminal {
            device,
            terminal: terminal(),
        };
        let known = json!({"do": "terminal", "terminal": "t1", "action": {"action": "close"}});
        assert_eq!(close.before_v2().unwrap().body, Some(known));
    }
}
