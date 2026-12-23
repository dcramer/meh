mod serve;

use super::{
    hearing::a_message_sent_mid_turn_comes_before_its_answer,
    idle::{
        goes_on_after_its_idle_agent_exits, keeps_what_was_said_since_it_was_cleared,
        says_what_it_goes_on_with,
    },
    interrupting::goes_on_whatever_was_pressed,
    network::without_the_internet,
    site::Site,
    work::fixes_a_bug,
};
use meh_harness::processes::Environment;
use meh_proto::profile::Harness::{Antigravity, ClaudeCode, Codex};
use mehd::{
    adapter::Reply,
    harness::{
        LiveEnv, LiveHarness, LiveHarnesses, LiveStart,
        adapted::{Line, speaks},
    },
    runner::{
        AdapterSpec, ProviderSpec, SignInSpec, StartSession,
        server::{self, Part, RunnerArgs},
    },
};
use serve::{Native, serve};
use std::{os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc};
use tokio::{io::duplex, sync::watch};

const RUNS: &str = "MEH_TEST_SERVES";
const PIPE: usize = 1 << 20;

tokio::task_local! {
    static IS_SERVED: ();
}

fn over_the_protocol(case: impl Future<Output = ()>) {
    without_the_internet(IS_SERVED.scope((), case));
}

pub fn program(site: &Site) -> PathBuf {
    let mehd = PathBuf::from(env!("CARGO_BIN_EXE_mehd"));
    if IS_SERVED.try_with(|()| ()).is_err() {
        return mehd;
    }
    let tests = std::env::current_exe().unwrap();
    let lines = [
        "#!/bin/sh".to_owned(),
        "if [ \"$1 $2\" = 'runner --home' ]; then".to_owned(),
        format!("  export {RUNS}=\"$3|$5|$7\""),
        format!(
            "  exec '{}' harness::served::runs_our_agents_through_the_protocol --exact",
            tests.display()
        ),
        "fi".to_owned(),
        format!("exec '{}' \"$@\"\n", mehd.display()),
    ];
    let program = site.write("served/mehd", lines.join("\n"));
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

#[test]
fn runs_our_agents_through_the_protocol() {
    let Ok(given) = std::env::var(RUNS) else {
        return;
    };
    let [home, id, program] = given.split('|').collect::<Vec<_>>()[..] else {
        panic!("{given}");
    };
    let args = RunnerArgs {
        home: home.into(),
        id: id.to_owned(),
        program: program.into(),
        door: None,
        part: Part::Runs,
    };
    let harnesses = LiveHarnesses::default().each(|its| Box::new(Served(Arc::from(its))));
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let leaves = runtime.block_on(server::run(args, harnesses)).unwrap();
    std::process::exit(leaves.exit_code().into());
}

struct Served(Arc<dyn LiveHarness>);

impl LiveHarness for Served {
    fn start<'a>(
        &'a self,
        env: &'a LiveEnv,
        spec: StartSession,
        environment: Environment,
    ) -> Reply<'a, LiveStart> {
        let (ours, theirs) = duplex(PIPE);
        let (tells_it, ends) = watch::channel(false);
        let native = Native {
            harness: self.0.clone(),
            env: LiveEnv {
                program: env.program.clone(),
                agent_socket: env.agent_socket.clone(),
                host: env.host.clone(),
            },
            spec: spec.clone(),
            environment: environment.clone(),
        };
        let (is_serving, serves) = watch::channel(());
        tokio::spawn(async move {
            serve(native, theirs, ends).await;
            drop(is_serving);
        });
        let (reader, writer) = tokio::io::split(ours);
        let line = Line {
            reader,
            writer,
            ends: Box::new(move || {
                let _ = tells_it.send(true);
                let mut serves = serves.clone();
                Box::pin(async move { while serves.changed().await.is_ok() {} })
            }),
        };
        let adapter = AdapterSpec {
            name: spec.harness.name().to_owned(),
            protocol: 2,
            ..AdapterSpec::default()
        };
        let sign_in = SignInSpec {
            provider: Some(ProviderSpec::default()),
            ..SignInSpec::default()
        };
        let spec = StartSession { sign_in, ..spec };
        Box::pin(async move { Ok(speaks(env, adapter, spec, line, None, &environment).await) })
    }
}

macro_rules! served {
    ($($name:ident: $case:expr;)+) => {$(
        #[test]
        #[ignore = "needs scripts/agents-for-tests.sh"]
        fn $name() {
            over_the_protocol($case);
        }
    )+};
}

served! {
    claude_fixes_a_bug: fixes_a_bug(ClaudeCode);
    codex_fixes_a_bug: fixes_a_bug(Codex);
    claude_goes_on_whatever_was_pressed: goes_on_whatever_was_pressed(ClaudeCode);
    codex_goes_on_whatever_was_pressed: goes_on_whatever_was_pressed(Codex);
    claude_reads_a_message_mid_turn: a_message_sent_mid_turn_comes_before_its_answer(ClaudeCode);
    codex_reads_a_message_mid_turn: a_message_sent_mid_turn_comes_before_its_answer(Codex);
    claude_says_what_it_goes_on_with: says_what_it_goes_on_with();
    claude_keeps_what_was_said_since_it_was_cleared: keeps_what_was_said_since_it_was_cleared();
    antigravity_goes_on_after_it_exits: goes_on_after_its_idle_agent_exits(Antigravity);
}
