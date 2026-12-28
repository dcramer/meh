use super::{checks, limits, protocol as wire, who};
use crate::{
    adapter::{Asks, Known},
    now_ms,
    rpc::{self, Peer, RpcError},
    runner::AdapterSpec,
};
use meh_proto::{
    profile::{Account, Model},
    quota::Reading,
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncWrite};

const LARGEST: u64 = 16 * 1024 * 1024;
const SHORTEST_SESSION: usize = 16;
const WITHIN: Duration = Duration::from_secs(60);

pub struct Probe {
    adapter: AdapterSpec,
    as_it_is: bool,
    peer: Peer,
}

fn is_of(session: &str, keeps_in: &Path, path: &Path) -> bool {
    let is_there = |keeps_in: PathBuf| {
        let around = path.parent()?.canonicalize().ok()?;
        let name = path.file_name()?.to_str()?;
        Some(around.starts_with(keeps_in) && name.contains(session))
    };
    session.len() >= SHORTEST_SESSION
        && keeps_in.canonicalize().ok().and_then(is_there) == Some(true)
}

impl Probe {
    pub async fn open(
        adapter: &AdapterSpec,
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        open: &wire::Open,
    ) -> Result<Self, String> {
        let (peer, _) = rpc::connect_within(LARGEST, |_| Ok(()), reader, writer, None);
        let its = Self {
            adapter: adapter.clone(),
            as_it_is: matches!(open.pays, Some(wire::Pays::Local { .. })),
            peer,
        };
        its.asks::<serde_json::Value>(wire::OPEN, open).await?;
        Ok(its)
    }

    async fn reply<A: DeserializeOwned>(
        &self,
        method: &str,
        asked: &impl Serialize,
    ) -> Result<Result<A, RpcError>, String> {
        let name = &self.adapter.name;
        let asked = serde_json::to_value(asked).expect("the protocol is plain JSON");
        let reply = tokio::time::timeout(WITHIN, self.peer.request(method, asked)).await;
        match reply.map_err(|_| format!("{name} took too long to answer"))? {
            Err(error) => Ok(Err(error)),
            Ok(reply) => serde_json::from_value(reply)
                .map(Ok)
                .map_err(|error| format!("{name}'s adapter answered something odd: {error}")),
        }
    }

    async fn asks<A: DeserializeOwned>(
        &self,
        method: &str,
        asked: &impl Serialize,
    ) -> Result<A, String> {
        let reply = self.reply(method, asked).await?;
        reply.map_err(|error| error.to_string())
    }

    pub async fn who(&self) -> Result<Option<Account>, String> {
        let its: wire::IsIn = self.asks(wire::WHO, &serde_json::json!({})).await?;
        who::read(its.who, &self.adapter, self.as_it_is)
    }

    pub async fn limits(&self) -> Result<Option<Vec<Reading>>, String> {
        let its: wire::Left = self.asks(wire::LIMITS, &serde_json::json!({})).await?;
        let read = its.limits.map(|its| limits::read(its, now_ms()));
        read.transpose().map_err(|why| self.odd(&why))
    }

    fn odd(&self, why: &str) -> String {
        format!("{}'s adapter {why}", self.adapter.name)
    }

    pub async fn models(&self) -> Result<Vec<Model>, String> {
        let its: wire::Models = self.asks(wire::MODELS, &serde_json::json!({})).await?;
        checks::models(its.models).map_err(|why| self.odd(&why))
    }

    pub async fn answer_once(&self, text: &str, choice: wire::Choice) -> Result<String, String> {
        let text = text.to_owned();
        let said: wire::Replied = self.asks(wire::ASK, &wire::Ask { text, choice }).await?;
        Ok(said.text)
    }

    pub async fn what_it_heard(&self, asks: &Asks) -> Result<Known, String> {
        let asked = wire::WhatItHeard {
            session: asks.session.clone(),
            messages: asks.handovers.clone(),
            last_known: asks.last_known.clone(),
        };
        let heard: wire::ItHeard = match self.reply(wire::WHAT_IT_HEARD, &asked).await? {
            Err(RpcError::Refused(wire::SESSION_GONE, ..)) => return Ok(Known::NoSession),
            reply => reply.map_err(|error| error.to_string())?,
        };
        let was_asked = asks.handovers.iter();
        let handovers = was_asked.filter(|it| heard.messages.contains(it));
        Ok(Known::Has {
            handovers: handovers.cloned().collect(),
            would_show_the_rest: heard.knows_all,
        })
    }

    pub async fn files(&self, session: &str) -> Result<wire::Files, String> {
        let asked = wire::FilesOf {
            session: session.to_owned(),
        };
        let its: wire::Files = self.asks(wire::FILES, &asked).await?;
        let mut all = its.records.iter().chain(&its.leftovers);
        if let Some(odd) = all.find(|path| !is_of(session, &self.adapter.keeps_in, path)) {
            let (name, odd) = (&self.adapter.name, odd.display());
            return Err(format!(
                "{name} named a file that isn't this session's: {odd}"
            ));
        }
        Ok(its)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::adapted::protocol::KEYS_ONLY;
    use meh_harness::fuzz_helpers as odd;
    use meh_proto::id::{ProfileId, ThreadId};
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    const ONE: &str = "0b1e6f2c-one-session";

    async fn that_answers(answers: impl Fn(&str) -> Value + Send + 'static) -> Probe {
        that_keeps_in("/kept".into(), answers).await
    }

    async fn that_keeps_in(
        keeps_in: PathBuf,
        answers: impl Fn(&str) -> Value + Send + 'static,
    ) -> Probe {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let (reader, mut writer) = tokio::io::split(theirs);
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let asked: Value = serde_json::from_str(&line).unwrap();
                let mut said = answers(asked["method"].as_str().unwrap());
                said["jsonrpc"] = json!("2.0");
                said["id"] = asked["id"].clone();
                let line = format!("{said}\n");
                writer.write_all(line.as_bytes()).await.unwrap();
            }
        });
        let (reader, writer) = tokio::io::split(ours);
        let open = wire::Open {
            protocol: KEYS_ONLY,
            program: "/agent".into(),
            keeps_in: keeps_in.clone(),
            provider: None,
            pays: None,
        };
        let odd = AdapterSpec {
            name: "Odd".to_owned(),
            keeps_in,
            ..AdapterSpec::default()
        };
        Probe::open(&odd, reader, writer, &open).await.unwrap()
    }

    fn asks() -> Asks {
        Asks {
            thread: ThreadId::made_at(1),
            profile: ProfileId::made_at(1),
            session: "one".to_owned(),
            handovers: vec!["m1".to_owned(), "m2".to_owned()],
            last_known: None,
        }
    }

    #[tokio::test]
    async fn whatever_it_answers_is_refused_or_can_be_passed_on() {
        let mut models = 0;
        for seed in odd::SEEDS {
            let probe = that_answers(move |method| {
                let mut said = match method {
                    "who" => {
                        json!({"who": {"signed_in": {"email": "dana@acme.dev", "plan": "max"}}})
                    }
                    "limits" => {
                        json!({"limits": [{"window": "week", "used_percent": 12, "resets_at_ms": 9}]})
                    }
                    "models" => {
                        json!({"models": [{"id": "one", "name": "One", "efforts": ["low", "high"]}]})
                    }
                    "what_it_heard" => json!({"messages": ["m1", "m3"], "knows_all": true}),
                    "files" => json!({"records": ["/kept/one"], "leftovers": []}),
                    _ => return json!({"result": {}}),
                };
                if seed > 0 {
                    odd::spoil(&mut said, &mut odd::dice(seed));
                }
                json!({"result": said})
            });
            let probe = probe.await;
            if let Ok(Some(account)) = probe.who().await {
                odd::comes_through(&account);
            }
            if let Ok(Some(limits)) = probe.limits().await {
                odd::comes_through(&limits);
            }
            if let Ok(all) = probe.models().await {
                odd::comes_through(&all);
                models += all.len();
            }
            let asks = asks();
            if let Ok(Known::Has { handovers, .. }) = probe.what_it_heard(&asks).await {
                assert!(handovers.iter().all(|it| asks.handovers.contains(it)));
            }
            if let Ok(files) = probe.files(ONE).await {
                assert!(files.records.is_empty() && files.leftovers.is_empty());
            }
        }
        assert!(models > 300, "only {models} were read");
    }

    #[tokio::test]
    async fn only_messages_it_was_asked_about_count_as_heard() {
        let probe = that_answers(
            |_| json!({"result": {"messages": ["m2", "m9", "m2"], "knows_all": true}}),
        );
        let known = probe.await.what_it_heard(&asks()).await.unwrap();
        let expected = Known::Has {
            handovers: vec!["m2".to_owned()],
            would_show_the_rest: true,
        };
        assert_eq!(known, expected);
    }

    #[tokio::test]
    async fn a_session_is_only_gone_if_it_says_so() {
        let gone = that_answers(|method| match method {
            wire::OPEN => json!({"result": {}}),
            _ => json!({"error": {"code": wire::SESSION_GONE, "message": "none"}}),
        });
        let known = gone.await.what_it_heard(&asks()).await;
        assert_eq!(known, Ok(Known::NoSession));
        let broken = that_answers(|method| match method {
            wire::OPEN => json!({"result": {}}),
            _ => json!({"error": {"code": -1, "message": "can't read it"}}),
        });
        let known = broken.await.what_it_heard(&asks()).await;
        assert!(known.unwrap_err().contains("can't read it"));
        let odd = that_answers(|_| json!({"result": {}}));
        assert!(odd.await.what_it_heard(&asks()).await.is_err());
    }

    #[tokio::test]
    async fn it_can_only_name_files_of_the_session_it_was_asked_about() {
        let folder = meh_testing::TestDir::new();
        let (kept, home) = (folder.join("kept"), folder.join("home"));
        for path in [kept.join("sessions"), home.join(format!("notes-{ONE}"))] {
            std::fs::create_dir_all(path).unwrap();
        }
        let named_for = async |session: &str, path: PathBuf, field: &str| {
            let said = json!({ "records": [], field: [path] });
            let probe = that_keeps_in(kept.clone(), move |_| json!({ "result": said }));
            probe.await.files(session).await
        };
        let named = async |path, field: &str| named_for(ONE, path, field).await;
        let own = kept.join(format!("sessions/2026_{ONE}.jsonl"));
        assert_eq!(named(own, "records").await.unwrap().records.len(), 1);
        for odd in [
            kept.clone(),
            kept.join("sessions"),
            kept.join("sessions/two.jsonl"),
            kept.join(format!("../home/notes-{ONE}")),
            home.join(format!("notes-{ONE}")),
            format!("sessions/{ONE}").into(),
        ] {
            assert!(named(odd.clone(), "records").await.is_err(), "{odd:?}");
            assert!(named(odd.clone(), "leftovers").await.is_err(), "{odd:?}");
        }
        let all = named_for("s", kept.join("sessions"), "records").await;
        assert!(all.is_err(), "that would be everyone's");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&home, kept.join("elsewhere")).unwrap();
            let through_a_link = kept.join(format!("elsewhere/notes-{ONE}"));
            assert!(named(through_a_link, "records").await.is_err());
        }
    }
}
