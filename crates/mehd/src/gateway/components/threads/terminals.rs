use super::{State, following::Wake};
use crate::gateway::{
    Gateway, GatewayError, Result, View,
    shared::{
        access::Caller,
        api::{DeviceRelay, Goes, Listener, asks},
    },
};
use meh_link::{
    api::{
        TerminalAction, TerminalChunk,
        for_worker::Terminal,
        terminals::{CloseTerminal, FollowTerminal, ResizeTerminal, TerminalNews, TypeInTerminal},
    },
    pairing::Bytes,
};
use meh_proto::id::DeviceId;
use std::{collections::HashMap, time::Duration};
use tokio::sync::broadcast::{self, error::RecvError};

const CHUNKS_HELD: usize = 256;
const READS_WITHIN: Duration = Duration::from_secs(40);

type Heard = (DeviceId, Wake<TerminalChunk>);

#[derive(Default)]
pub struct Terminals(HashMap<String, broadcast::Sender<Heard>>);

pub fn has_output(view: &View, device: DeviceId, terminal: &str, chunk: TerminalChunk) {
    if let Some(followed) = view.mine::<State>().terminals.0.get(terminal) {
        let _ = followed.send((device, Wake::News(chunk)));
    }
}

fn wakes(view: &View, device: DeviceId, wake: &Wake<TerminalChunk>) {
    for followed in view.mine::<State>().terminals.0.values() {
        let _ = followed.send((device, wake.clone()));
    }
}

pub fn disconnected(view: &View, device: DeviceId) {
    wakes(view, device, &Wake::Away);
}

pub fn is_back(view: &View, device: DeviceId) {
    wakes(view, device, &Wake::Back);
}

pub fn listens_to(view: &mut View, terminal: &str) -> broadcast::Receiver<Heard> {
    let terminals = &mut view.mine_mut::<State>().terminals.0;
    terminals.retain(|_, followed| followed.receiver_count() > 0);
    let followed = terminals.entry(terminal.to_owned());
    followed
        .or_insert_with(|| broadcast::channel(CHUNKS_HELD).0)
        .subscribe()
}

fn whats_new(chunk: TerminalChunk, so_far: bool, seen: &mut u64) -> Option<TerminalNews> {
    let TerminalChunk { at, bytes } = chunk;
    let end = at + bytes.0.len() as u64;
    if end <= *seen {
        return None;
    }
    let skip = seen.saturating_sub(at) as usize;
    let news = TerminalNews::Output {
        at: at.max(*seen),
        bytes: Bytes(bytes.0[skip..].to_vec()),
        so_far,
    };
    *seen = end;
    Some(news)
}

struct Following {
    gateway: Gateway,
    caller: Caller,
    asked: FollowTerminal,
}

impl Following {
    async fn so_far(&mut self) -> Result<Option<TerminalNews>> {
        let read = Terminal {
            terminal: self.asked.terminal.clone(),
            action: TerminalAction::Read,
        };
        let device = self.asked.device;
        match asks(&self.gateway, &self.caller, device, read, READS_WITHIN).await {
            Ok(Some(chunk)) => Ok(whats_new(chunk, true, &mut self.asked.after)),
            Ok(None) | Err(GatewayError::Worker(_)) => Ok(Some(TerminalNews::Closed)),
            Err(GatewayError::Offline(_) | GatewayError::CutOff(_)) => {
                Ok(Some(TerminalNews::Offline))
            }
            Err(error) => Err(error),
        }
    }

    async fn goes(mut self, listener: Listener<TerminalNews>) -> Result<()> {
        loop {
            let terminal = &self.asked.terminal;
            let mut output = self
                .gateway
                .with(|core| listens_to(&mut core.view(), terminal));
            let mut news = self.so_far().await?;
            loop {
                if let Some(news) = news.take()
                    && (!listener.hears(&news).await || news == TerminalNews::Closed)
                {
                    return Ok(());
                }
                let heard = output.recv().await;
                news = match heard {
                    Ok((device, _)) if device != self.asked.device => None,
                    Ok((_, Wake::News(chunk))) if chunk.bytes.0.is_empty() => {
                        Some(TerminalNews::Closed)
                    }
                    Ok((_, Wake::News(chunk))) => whats_new(chunk, false, &mut self.asked.after),
                    Ok((_, Wake::Away)) => Some(TerminalNews::Offline),
                    Ok((_, Wake::Back)) | Err(RecvError::Lagged(_)) => break,
                    Err(RecvError::Closed) => return Ok(()),
                };
            }
        }
    }
}

pub async fn follow_terminal(
    gateway: Gateway,
    caller: Caller,
    asked: FollowTerminal,
    listener: Listener<TerminalNews>,
) -> Result<Goes> {
    let following = Following {
        gateway,
        caller,
        asked,
    };
    Ok(Box::pin(async move {
        if let Err(error) = following.goes(listener).await {
            tracing::warn!("exception.message" = %error, "stopped following a terminal");
        }
    }))
}

impl DeviceRelay for TypeInTerminal {
    type Command = Terminal;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> Terminal {
        let bytes = self.bytes.clone();
        Terminal {
            terminal: self.terminal.clone(),
            action: TerminalAction::Type { bytes },
        }
    }
}

impl DeviceRelay for ResizeTerminal {
    type Command = Terminal;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> Terminal {
        let (rows, columns) = (self.rows, self.columns);
        Terminal {
            terminal: self.terminal.clone(),
            action: TerminalAction::Resize { rows, columns },
        }
    }
}

impl DeviceRelay for CloseTerminal {
    type Command = Terminal;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> Terminal {
        Terminal {
            terminal: self.terminal.clone(),
            action: TerminalAction::Close,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_byte_is_shown_once() {
        let mut seen = 0;
        let mut say = |at, text: &str| {
            let bytes = Bytes(text.into());
            whats_new(TerminalChunk { at, bytes }, false, &mut seen)
        };
        let output = |at, text: &str| {
            let bytes = Bytes(text.into());
            Some(TerminalNews::Output {
                at,
                bytes,
                so_far: false,
            })
        };
        assert_eq!(say(0, "hello"), output(0, "hello"));
        assert_eq!(say(3, "lo wor"), output(5, " wor"));
        assert_eq!(say(0, "hello"), None);
        assert_eq!(say(20, "later"), output(20, "later"));
    }
}
