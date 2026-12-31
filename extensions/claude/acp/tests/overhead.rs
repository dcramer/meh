use agent_client_protocol_schema::v2::{AgentNotification, UpdateSessionNotification};
use meh_acp_client::{Client, Message};
use meh_claude::translator::Translator;
use meh_claude_acp::{Adapter, SessionStart};
use serde_json::Value;
use std::{fs, hint::black_box, path::Path, time::Instant};

const ROUNDS: usize = 200;
const NOW: u64 = 1_798_677_000_000;

fn acp(messages: &[Value], over_the_wire: bool) -> usize {
    let mut adapter = Adapter::new(SessionStart {
        session: "s".into(),
        folder: "/work".into(),
        is_resumed: false,
        has_no_plans: true,
        thinks_in_notes: false,
    });
    let mut client = Client::new("s", "/work", Default::default(), true);
    let mut bytes = 0;
    for message in messages {
        for mut said in adapter.message(message, NOW) {
            if over_the_wire
                && let Message::Notification(notification) = &mut said
                && let AgentNotification::UpdateSessionNotification(news) = &mut **notification
            {
                let line = serde_json::to_string(news).unwrap();
                bytes += line.len();
                **news = serde_json::from_str::<UpdateSessionNotification>(&line).unwrap();
            }
            black_box(client.read(said, NOW));
        }
    }
    bytes
}

#[test]
#[ignore = "a measurement"]
fn how_long_a_message_takes() {
    let folder =
        Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("tests/recordings");
    let sessions = fs::read_dir(folder).unwrap().map(|file| {
        let lines = fs::read_to_string(file.unwrap().path()).unwrap();
        let lines = lines
            .lines()
            .map(|line| serde_json::from_str(line).unwrap());
        let said = lines.map(|line: Value| line["params"]["message"].clone());
        said.filter(|message| !message.is_null()).collect()
    });
    let sessions: Vec<Vec<Value>> = sessions.collect();
    let many = ROUNDS * sessions.iter().map(Vec::len).sum::<usize>();
    let time = |name: &str, run: &dyn Fn(&[Value]) -> usize| {
        let began = Instant::now();
        let bytes: usize = (0..ROUNDS)
            .flat_map(|_| &sessions)
            .map(|messages| run(messages))
            .sum();
        let each = began.elapsed().as_nanos() / many as u128;
        println!("{name}: {each} ns a message, {} bytes", bytes / many);
    };
    time("today", &|messages| {
        let mut claude = Translator::new("/work");
        for message in messages {
            black_box(claude.message(message, NOW));
        }
        0
    });
    time("acp, typed", &|messages| acp(messages, false));
    time("acp, as JSON", &|messages| acp(messages, true));
}
