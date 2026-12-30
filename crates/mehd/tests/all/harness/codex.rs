use super::{
    bench::{Bench, ends, ends_with},
    host::{IN_A_BIG_CONNECTOR, Meh, SKILL, WHAT_THE_SKILL_IS_FOR, what_codex_lists_of_it},
    mind::Does,
    network::{Certificate, PretendAnthropic},
    site::Site,
};
use meh_proto::{
    event::{EventKind, StepStatus, TurnEnd},
    profile::Harness,
};
use mehd::{adapter::Catalog, tools::definitions::INSTRUCTIONS, worker::Update};
use serde_json::{Value, json};
use std::{collections::BTreeMap, process::Command};

const GETS_EVERY_TOOL_ON_A_PLAN: &str = "gpt-5.5";
const ASKS: &str = "Go /ship, then $look";
const GO: &str = "Go $acme-skills:ship, then $look";
const GET_HELP: &str = "Get help";
const GET_AUDIO: &str = "Get audio";
const HELPS: &str = "Look around";
const RUNS: [&str; 2] = ["echo port $PORT", "git status --short"];

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_uses_mehs_tools_and_runs_its_hook() {
    try_with(false).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/agents-for-tests.sh"]
async fn codex_works_on_a_chatgpt_plan() {
    try_with(true).await;
}

async fn try_with(plan: bool) {
    let site = Site::new();
    site.has_the_skill_look(".agents/skills");
    site.is_a_repository();
    let skills = site.path("skills");
    let meh = Meh::with_a_skill(&skills);
    let certificate = Certificate::for_anthropic();
    let anthropic = PretendAnthropic::as_an_address_and_a_proxy(&certificate).await;
    let mut bench = Bench::at(site, Harness::Codex, meh, anthropic).await;
    let openai = bench.openai.account.clone();
    if plan {
        let mut codex = Command::new(bench.program());
        let listed = codex.args(["debug", "models", "--bundled"]).output();
        let mut openai = openai.lock().unwrap();
        openai.models = serde_json::from_slice(&listed.unwrap().stdout).unwrap();
        openai.key = "access-1".to_owned();
        bench.on_a_chatgpt_plan = true;
        bench.choice.model = GETS_EVERY_TOOL_ON_A_PLAN.to_owned();
    } else {
        bench.uses_a_pretend_provider();
        bench.sign_in.api_key = Some("made-up".to_owned());
    }
    let catalogue = openai.lock().unwrap().models.clone();
    let runs = |command: &str| Does::uses("exec_command", json!({"cmd": command}));
    let renews = openai.clone();
    let runners = bench.runners.known.clone();
    bench.mind().plans(
        GO,
        vec![
            Box::new(move |_| runs(RUNS[0])),
            Box::new(move |_| {
                if plan {
                    renews.lock().unwrap().key = "access-2".to_owned();
                    Bench::set_plan_token(&runners, "access-2".to_owned());
                }
                runs(RUNS[1])
            }),
            Box::new(|_| Does::uses("mcp__meh__user_notify", json!({"message": "from a tool"}))),
            Box::new(|_| Does::Says("Nothing more to do.".to_owned())),
        ],
    );
    bench.mind().plans(
        GET_HELP,
        vec![
            Box::new(|_| Does::uses("multi_agent_v1__spawn_agent", json!({"message": HELPS}))),
            Box::new(|asked| match helper_in(asked) {
                Some(id) => Does::uses("multi_agent_v1__wait_agent", json!({"targets": [id]})),
                None => Does::Says("No helper started.".to_owned()),
            }),
            Box::new(|_| Does::Says("It helped.".to_owned())),
        ],
    );
    bench.mind().plans(
        GET_AUDIO,
        vec![
            Box::new(|_| {
                Does::uses(
                    "mcp__meh__user_notify",
                    json!({"message": "clip", "audio": true}),
                )
            }),
            Box::new(|_| Does::Says("Heard it.".to_owned())),
        ],
    );
    let (agents, worker) = bench.start();
    let mut updates = worker.updates();
    let thread = bench.thread(&worker, ASKS).await;
    let (end, usage) = ends_with(&mut updates).await;
    assert_eq!(end, TurnEnd::Finished);
    assert!(usage.output > 0);
    let heard = bench.openai.heard();
    let (keys, asked): (Vec<_>, Vec<_>) = heard
        .into_iter()
        .map(|asked| (asked.paid_with, asked.request))
        .unzip();
    let sent = asked[0]["input"].to_string();
    for opened in [GO, "<name>acme-skills:ship</name>", "<name>look</name>"] {
        assert!(sent.contains(opened), "{opened}: {sent}");
    }
    let calls = bench.meh.0.lock().unwrap().clone();
    let port = worker.local(thread).unwrap().port.unwrap();
    let last = asked.last().unwrap()["input"].to_string();
    assert!(
        last.contains(&format!("port {port}")),
        "the thread's port reached its commands"
    );
    assert_eq!(
        worker.tool_done_count(thread),
        3,
        "the hook says when a tool is done"
    );
    assert!(
        last.contains("Noted for the person."),
        "the tool's answer came back"
    );
    if plan {
        assert_eq!(keys.first().unwrap(), "Bearer access-1");
        assert_eq!(keys.last().unwrap(), "Bearer access-2", "{keys:?}");
        assert_allowed(&asked);
    } else {
        assert!(keys.iter().all(|key| key == "Bearer made-up"), "{keys:?}");
        assert!(openai.lock().unwrap().refused.is_empty());
    }
    assert!(
        !bench.account.join("auth.json").exists(),
        "Codex kept the key"
    );
    let notes = calls.iter().filter(|(_, name, _)| name == "user_notify");
    assert_eq!(notes.count(), 1, "{calls:?}");
    assert!(calls.iter().all(|(by, ..)| *by == thread));
    let log = worker.after(thread, 0, 100).unwrap();
    let steps = log.iter().filter_map(|event| match &event.kind {
        EventKind::Step(step) => Some((step.subject.clone(), step.status)),
        _ => None,
    });
    let ended: BTreeMap<_, _> = steps.collect();
    assert_eq!(
        ended,
        RUNS.map(|command| (command.to_owned(), StepStatus::Done))
            .into(),
        "meh's own tools show themselves"
    );
    let first_asked = asked[0].clone();
    for asked in &asked {
        assert_eq!(asked["tools"], first_asked["tools"], "the cache stays good");
        assert_left_alone(asked, &catalogue);
        assert!(asked["input"].to_string().contains(SKILL), "{asked}");
        assert!(tools(asked).to_string().contains(&told()));
    }
    agents
        .title((thread, bench.profile), &bench.choice.model, "Go")
        .await
        .unwrap();
    for asked in bench.openai.heard() {
        assert_left_alone(&asked.request, &catalogue);
    }
    worker.delete(thread).await.unwrap();
    let mut kinds = BTreeMap::new();
    for about in catalogue["models"].as_array().unwrap() {
        if about["visibility"] == "list" {
            let kind = format!(
                "{} {} {}",
                about["tool_mode"], about["multi_agent_version"], about["input_modalities"]
            );
            kinds.insert(kind, about["slug"].as_str().unwrap().to_owned());
        }
    }
    assert_eq!(kinds.len() > 1, plan);
    for name in kinds.into_values() {
        bench.openai.heard();
        bench.choice.model.clone_from(&name);
        let thread = bench.thread(&worker, "Go on").await;
        assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{name}");
        let heard = bench.openai.heard().into_iter();
        let asked: Vec<_> = heard.map(|asked| asked.request).collect();
        assert_eq!(asked[0]["model"], *name);
        let first = asked[0].to_string();
        assert!(first.contains("Leave a note"), "{name} has meh's tools");
        assert!(first.contains(&told()), "{name} knows all of what meh says");
        assert!(first.contains(&what_codex_lists_of_it()), "{name}: {first}");
        for skill in [SKILL, WHAT_THE_SKILL_IS_FOR] {
            assert!(first.contains(skill), "{name} lists {skill}: {first}");
        }
        assert_eq!(
            first.contains(IN_A_BIG_CONNECTOR),
            name == GETS_EVERY_TOOL_ON_A_PLAN,
            "{name} looks up a connector's tools"
        );
        assert_allowed(&asked);
        if plan {
            bench.say(&worker, thread, GET_AUDIO).await;
            assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{name}");
            bench.say(&worker, thread, GET_HELP).await;
            assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{name}");
            bench.say(&worker, thread, "Go on").await;
            assert_eq!(ends(&mut updates).await, TurnEnd::Finished, "{name}");
            let heard = bench.openai.heard().into_iter();
            let asked: Vec<_> = heard.map(|asked| asked.request).collect();
            let by_the_helper = |asked: &&Value| {
                let input = asked["input"].to_string();
                input.contains(HELPS) && !input.contains(GET_HELP)
            };
            assert_eq!(asked.iter().filter(by_the_helper).count(), 1, "{name}");
            assert_allowed(&asked);
        }
        worker.delete(thread).await.unwrap();
    }
    if plan {
        openai.lock().unwrap().is_out = true;
        GETS_EVERY_TOOL_ON_A_PLAN.clone_into(&mut bench.choice.model);
        let thread = bench.thread(&worker, ASKS).await;
        let mut has_paused = false;
        loop {
            let Update::Event { event, .. } = meh_testing::soon(updates.recv()).await.unwrap()
            else {
                continue;
            };
            match event.kind {
                EventKind::Paused { tries_again, .. } => has_paused |= tries_again,
                EventKind::TurnFinished { .. } => break,
                _ => {}
            }
        }
        assert!(has_paused);

        openai.lock().unwrap().is_out = false;
        bench.say(&worker, thread, "There's room again.").await;
        while ends(&mut updates).await != TurnEnd::Finished {}
        let asked = bench.openai.heard()[0].request["input"].to_string();
        for said in [GO, "There's room again."] {
            let said = format!("\"text\":{}", json!(said));
            assert!(
                asked.contains(&said),
                "Codex remembers what it was asked: {asked}"
            );
        }
        worker.delete(thread).await.unwrap();
    }
}

fn told() -> String {
    let told = json!(INSTRUCTIONS).to_string();
    told.trim_matches('"').to_owned()
}

fn tools(asked: &Value) -> Value {
    let input = asked["input"].as_array().unwrap().iter();
    let later = input.filter(|item| item["type"] == "additional_tools");
    later
        .chain([asked])
        .map(|from| from["tools"].clone())
        .collect()
}

fn assert_left_alone(asked: &Value, catalogue: &Value) {
    let input = asked["input"].as_array().unwrap().iter();
    let said: Vec<_> = input
        .filter(|item| item["type"] != "additional_tools")
        .collect();
    assert!(!json!(said).to_string().contains(&told()), "{said:#?}");
    let mut listed = catalogue["models"].as_array().unwrap().iter();
    if let Some(about) = listed.find(|about| about["slug"] == asked["model"]) {
        let first = &said[0]["content"][0]["text"];
        assert_eq!(*first, about["base_instructions"], "{}", asked["model"]);
    }
}

fn helper_in(asked: &str) -> Option<String> {
    let (_, after) = asked.rsplit_once(r#"\"agent_id\":\""#)?;
    let (id, _) = after.split_once('\\')?;
    Some(id.to_owned())
}

fn assert_allowed(asked: &[Value]) {
    for asked in asked {
        let input = asked["input"].as_array().unwrap().iter();
        for item in input.clone() {
            let kind = item["type"].as_str().unwrap();
            let fine = [
                "additional_tools",
                "message",
                "reasoning",
                "function_call",
                "function_call_output",
                "custom_tool_call",
                "custom_tool_call_output",
            ];
            assert!(fine.contains(&kind), "{}: {item}", asked["model"]);
            let parts = item["content"]
                .as_array()
                .or_else(|| item["output"].as_array());
            for part in parts.into_iter().flatten() {
                let kind = part["type"].as_str().unwrap_or_default();
                let fine = ["input_text", "output_text", "input_image", "input_file"];
                assert!(fine.contains(&kind), "{}: {item}", asked["model"]);
            }
        }
        let later = input.filter(|item| item["type"] == "additional_tools");
        for tools in later.chain([asked]) {
            for tool in tools["tools"].as_array().into_iter().flatten() {
                let kind = tool["type"].as_str().unwrap();
                let fine = ["function", "custom", "namespace", "web_search"];
                assert!(fine.contains(&kind), "{}: {tool}", asked["model"]);
            }
        }
    }
}
