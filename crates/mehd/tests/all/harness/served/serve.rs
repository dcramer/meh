use meh_harness::processes::Environment;
use meh_proto::{
    event::{EventKind, Live, ModelChoice, TurnEnd},
    id::QuestionId,
};
use mehd::{
    adapter::Output,
    harness::{
        LiveAgent, LiveEnv, LiveHarness, LiveStart,
        adapted::protocol::{self as wire, Said},
    },
    runner::{Capabilities, GivenBack, NotSent, StartSession},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream},
    sync::{mpsc, watch},
};

const LOOKS_IF_IT_RESTS_EVERY: Duration = Duration::from_millis(50);
const FAILED: i64 = -1;

pub struct Native {
    pub harness: Arc<dyn LiveHarness>,
    pub env: LiveEnv,
    pub spec: StartSession,
    pub environment: Environment,
}

type Refusal = (i64, String);

fn read<T: DeserializeOwned>(params: &Value) -> T {
    serde_json::from_value(params.clone()).unwrap_or_else(|error| panic!("{error}: {params}"))
}

fn shown(what: impl Serialize) -> Value {
    serde_json::to_value(what).unwrap()
}

fn choice(asked: wire::Choice) -> ModelChoice {
    ModelChoice {
        model: asked.model,
        effort: asked.effort,
    }
}

fn not_sent(why: NotSent) -> Refusal {
    let code = match &why {
        NotSent::Refused(_) => FAILED,
        NotSent::Never(_) => wire::NEVER,
        NotSent::NotSignedIn => wire::NOT_SIGNED_IN,
        NotSent::Stopped => wire::STOPPED,
        NotSent::Unsure => wire::UNSURE,
    };
    (code, why.to_string())
}

fn failed(why: String) -> Refusal {
    (FAILED, why)
}

struct Serves {
    agent: Box<dyn LiveAgent>,
    says: mpsc::UnboundedSender<Value>,
    rests: Mutex<Option<(bool, bool)>>,
    answers: Mutex<HashMap<String, String>>,
}

impl Serves {
    fn can(&self, its: Capabilities) -> wire::Can {
        wire::Can {
            steer: its.steer,
            steers_at_once: its.steers_at_once,
            names_threads: its.names_threads,
            says_when_blocked: its.says_when_blocked,
            runs_in_the_background: true,
            moves_to_background: true,
        }
    }

    fn hands_over(&self, question: String, message: String) {
        self.answers.lock().unwrap().insert(question, message);
    }

    fn says(&self, said: &Said) {
        let _ = self.says.send(shown(said));
    }

    fn says_if_it_rests(&self) {
        let now = (
            self.agent.can_rest(),
            self.agent.may_begin_what_it_hasnt_read(),
        );
        if self.rests.lock().unwrap().replace(now) != Some(now) {
            let (can, may_begin) = now;
            self.says(&Said::Rests { can, may_begin });
        }
    }

    fn passes_on(&self, output: Output) {
        let begins = output == Output::Event(EventKind::TurnStarted);
        self.says(&self.said(output));
        if begins {
            self.rests.lock().unwrap().take();
        }
        self.says_if_it_rests();
    }

    fn said(&self, output: Output) -> Said {
        match output {
            Output::Event(event) | Output::FormQuestion(event) => event_said(event),
            Output::TurnFinished {
                end,
                usage,
                counted,
            } => Said::TurnEnded(wire::TurnEnded {
                how: match end {
                    TurnEnd::Finished => wire::Ended::Finished,
                    TurnEnd::Interrupted => wire::Ended::Stopped,
                    TurnEnd::Failed { error } => wire::Ended::Failed { error },
                },
                used: Some(*usage),
                counted: Some(*counted),
            }),
            Output::Live(live) => live_said(live),
            Output::Quota(readings) => {
                let one = |its: meh_proto::quota::Reading| wire::Limit {
                    limit: its.limit,
                    name: its.name,
                    window: its.window,
                    used_percent: its.used_percent,
                    resets_at_ms: its.resets_at_ms,
                };
                Said::Limits(wire::Limits {
                    limits: readings.into_iter().map(one).collect(),
                })
            }
            Output::Capabilities(its) => Said::Can(self.can(its)),
            Output::HasNoPlans(is_so) => Said::PlansNothing { is_so },
            Output::Session(session) => Said::Session { session },
            Output::Title(title) => Said::Named { title },
            Output::SignedOut => Said::SignedOut,
            Output::CutOff(error) => Said::CutOff { error },
            Output::Heard { handover, is_saved } => {
                let answer = self.answers.lock().unwrap().remove(&handover);
                Said::Heard {
                    message: answer.unwrap_or(handover),
                    saved: is_saved,
                }
            }
            Output::Dropped(message) => Said::Dropped { message },
        }
    }

    async fn answers(&self, method: &str, params: &Value) -> Result<Value, Refusal> {
        match method {
            wire::SAY => {
                let its: wire::Say = read(params);
                let choice = choice(its.choice);
                let sent = self.agent.send(&its.message, &its.content, &choice).await;
                sent.map(|()| json!({})).map_err(not_sent)
            }
            wire::STEER => {
                let its: wire::Steer = read(params);
                let sent = self.agent.steer(&its.message, &its.content).await;
                sent.map(|()| json!({})).map_err(not_sent)
            }
            wire::GIVE_BACK => {
                let its: wire::GiveBack = read(params);
                let given = self.agent.give_back(&its.message).await.map_err(failed)?;
                Ok(shown(wire::GivenBack {
                    given_back: match given {
                        GivenBack::Back => Some(true),
                        GivenBack::Read => Some(false),
                        GivenBack::CantSay => None,
                    },
                }))
            }
            wire::MOVE_TO_BACKGROUND => {
                let has_moved = self.agent.move_to_background().await.map_err(failed)?;
                Ok(shown(wire::Moved { has_moved }))
            }
            wire::STOP => {
                let stopped = self.agent.interrupt().await;
                stopped.map(|()| json!({})).map_err(failed)
            }
            wire::STOP_TASK => {
                let its: wire::StopTask = read(params);
                let stopped = self.agent.stop_task(&its.task).await;
                stopped.map(|()| json!({})).map_err(failed)
            }
            wire::ANSWER => {
                let its: wire::Answer = read(params);
                let question: QuestionId = its.question.parse().unwrap();
                self.hands_over(its.question, its.message);
                let answered = self.agent.answer(question, &its.answer).await;
                answered.map(|()| json!({})).map_err(not_sent)
            }
            _ => panic!("nothing serves {method}"),
        }
    }
}

fn event_said(event: EventKind) -> Said {
    match event {
        EventKind::TurnStarted => Said::TurnBegan,
        EventKind::TurnFinished {
            end,
            usage,
            nothing_for_you: false,
            goes_on: false,
        } => Said::TurnEnded(wire::TurnEnded {
            how: match end {
                TurnEnd::Finished => wire::Ended::Finished,
                TurnEnd::Interrupted => wire::Ended::Stopped,
                TurnEnd::Failed { error } => wire::Ended::Failed { error },
            },
            used: Some(usage),
            counted: None,
        }),
        EventKind::AgentMessage { id, content } => Said::Wrote(wire::Wrote {
            reply: id.to_string(),
            text: None,
            content,
        }),
        EventKind::Plan { items } => Said::Plan { items },
        EventKind::Compacted => Said::Compacted,
        EventKind::Step(step) => {
            assert_eq!(step.brief, None);
            Said::Step(wire::Step {
                id: step.id,
                kind: step.kind,
                subject: step.subject,
                status: step.status,
                files: step.files,
                result: step.result,
                tool: step.tool,
                about: step.about,
                helper: step.helper,
                input: step.mcp.and_then(|mcp| mcp.input),
            })
        }
        EventKind::Responded(its) => Said::Used(wire::Used {
            model: its.model,
            usage: its.usage,
            began_ms: its.began_ms,
            ended_ms: its.ended_ms,
            first_chunk_ms: its.first_chunk_ms,
            helper: its.helper,
            cut_off: its.cut_off,
        }),
        EventKind::ContextUsed(used) => Said::ContextUsed(used),
        EventKind::Blocked(blocked) => Said::Blocked(blocked),
        EventKind::Background { tasks } => Said::Background { tasks },
        EventKind::WakeUps { wake_ups } => Said::WakeUps { wake_ups },
        EventKind::Paused {
            window,
            until_ms,
            auto_resume,
            tries_again,
            cut_off: None,
        } => Said::Paused(wire::Paused {
            window,
            until_ms,
            auto_resume,
            tries_again,
        }),
        EventKind::Asked {
            id,
            question,
            choices,
            pick,
            blocks,
            offer: None,
        } => Said::Asks(wire::Question {
            question: id.to_string(),
            text: question,
            choices,
            pick,
            blocks,
        }),
        only_meh_says_this => panic!("the protocol has no {only_meh_says_this:?}"),
    }
}

fn live_said(live: Live) -> Said {
    match live {
        Live::Text { message, append } => Said::Writes {
            reply: message.to_string(),
            append,
        },
        Live::Trouble { text } => Said::Retries { why: text },
        Live::Thinking {
            summary: Some(summary),
        } => Said::Thinking { summary },
        Live::Thinking { summary: None } => Said::Thinks,
        Live::Background {
            task,
            command,
            output,
            last_output_ms,
        } => Said::BackgroundSaid(wire::BackgroundSaid {
            task,
            command,
            output,
            last_output_ms,
        }),
        Live::Workflow { task, workflow } => {
            let steps = workflow.steps.into_iter().map(|step| wire::WorkflowStep {
                name: step.name,
                agents: step.agents,
            });
            Said::Workflow(wire::Workflow {
                task,
                steps: steps.collect(),
            })
        }
        Live::Unknown => panic!("no agent says something unknown"),
    }
}

fn as_asked(spec: StartSession, start: wire::Start) -> StartSession {
    let before = start.before;
    assert_eq!(before.is_some(), start.session.is_some());
    StartSession {
        folder: start.folder,
        resume: start.session,
        choice: choice(start.choice),
        title: start.title,
        counted: before
            .as_ref()
            .map(|its| its.used.clone())
            .unwrap_or_default(),
        has_no_plans: before.is_some_and(|its| its.plans_nothing),
        skills: start.skills,
        ..spec
    }
}

fn response(id: &Value, answer: Result<Value, Refusal>) -> Value {
    match answer {
        Ok(result) => json!({"id": id, "result": result}),
        Err((code, why)) => json!({"id": id, "error": {"code": code, "message": why}}),
    }
}

pub async fn serve(native: Native, pipe: DuplexStream, mut ends: watch::Receiver<bool>) {
    let (reader, mut writer) = tokio::io::split(pipe);
    let (says, mut said) = mpsc::unbounded_channel::<Value>();
    let writes = tokio::spawn(async move {
        while let Some(mut message) = said.recv().await {
            message["jsonrpc"] = json!("2.0");
            if writer
                .write_all(format!("{message}\n").as_bytes())
                .await
                .is_err()
            {
                return;
            }
        }
        let _ = writer.shutdown().await;
    });
    let mut lines = BufReader::new(reader).lines();
    let first = lines.next_line().await.unwrap().expect("it's started");
    let first: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(first["method"], wire::START);
    let Native {
        harness,
        env,
        spec,
        environment,
    } = native;
    let spec = as_asked(spec, read(&first["params"]));
    let (agent, mut outputs) = match harness.start(&env, spec, environment).await {
        Ok(LiveStart::Started { agent, outputs }) => (agent, outputs),
        refused => {
            let why = match refused {
                Ok(LiveStart::NotSignedIn) => (wire::NOT_SIGNED_IN, String::new()),
                Ok(LiveStart::SessionGone) => (wire::SESSION_GONE, String::new()),
                Err(why) => failed(why),
                Ok(LiveStart::Started { .. }) => unreachable!(),
            };
            let _ = says.send(response(&first["id"], Err(why)));
            drop(says);
            let _ = writes.await;
            return;
        }
    };
    let serves = Arc::new(Serves {
        agent,
        says: says.clone(),
        rests: Mutex::default(),
        answers: Mutex::default(),
    });
    let started = wire::Started {
        session: serves.agent.session(),
        can: serves.can(serves.agent.capabilities()),
        who: None,
    };
    let _ = says.send(response(&first["id"], Ok(shown(started))));
    let mut looks = tokio::time::interval(LOOKS_IF_IT_RESTS_EVERY);
    loop {
        tokio::select! {
            biased;
            output = outputs.recv() => match output {
                Some(output) => serves.passes_on(output),
                None => break,
            },
            Ok(Some(line)) = lines.next_line() => {
                let asked: Value = serde_json::from_str(&line).unwrap();
                let (serves, says) = (serves.clone(), says.clone());
                tokio::spawn(async move {
                    let method = asked["method"].as_str().unwrap();
                    let answer = serves.answers(method, &asked["params"]).await;
                    serves.says_if_it_rests();
                    let _ = says.send(response(&asked["id"], answer));
                });
            }
            _ = looks.tick() => serves.says_if_it_rests(),
            Ok(_) = ends.changed() => break,
        }
    }
    let _ = serves.agent.close().await;
    drop((serves, says));
    let _ = writes.await;
}
