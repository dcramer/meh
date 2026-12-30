use super::{Owner, needs_a_sandbox, runners, sandbox_config, sandbox_launcher};
use meh_daemon_common::{home::Home, internet::Internet};
use meh_proto::id::ThreadId;
use mehd::{
    habitat::sandbox::{SandboxRuntimeConfig, layout::SandboxLayout},
    runner::{ScriptKind, StartScript, client::Runners, multi_runtime::SandboxHandle},
};
use std::{fs, sync::Arc};

#[tokio::test(flavor = "multi_thread")]
async fn its_dev_server_answers_outside_only_while_it_runs() {
    needs_a_sandbox().await;
    let folder = meh_testing::TestDir::new();
    let held = crate::Port::reserve();
    let port = held.number;
    let thread = ThreadId::made_at(1);
    let layout = SandboxLayout::for_thread(&folder.join("sandboxes"), thread);
    layout.create_dirs().unwrap();
    let work = folder.join("work");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("hello"), "from inside").unwrap();
    let config = SandboxRuntimeConfig {
        context: Arc::new(Owner {
            port: Some(port),
            ..Owner::default()
        }),
        ..sandbox_config(Home(folder.join("meh")), Internet::nowhere())
    };
    let its = sandbox_launcher(&folder, thread, &layout, &work, config);
    assert_eq!(its.preview_host(), None, "nobody runs there yet");
    let runners = runners(&its);
    let spec = StartScript {
        thread,
        kind: ScriptKind::Setup,
        script: "exec python3 -m http.server --bind 127.0.0.1 \"$PORT\"".to_owned(),
        folder: work,
        port: Some(port),
        path: None,
        limit_ms: 60_000,
    };
    let script = runners.runtime().start_script(spec.clone()).await.unwrap();
    let asks = async || {
        let http = meh_link::tls::internet().no_proxy().build().unwrap();
        let its = http.get(format!("http://localhost:{port}/hello"));
        its.send().await.ok()?.text().await.ok()
    };
    let said = meh_testing::until(asks, Option::is_some).await;
    assert_eq!(said.as_deref(), Some("from inside"));
    assert!(its.preview_host().is_some());
    {
        let _busy = does_nothing(&runners).await;
        assert_eq!(its.probe_local_port(port), Ok(true));
    }

    runners.runtime().stop_server(thread, port).await.unwrap();
    {
        let _busy = does_nothing(&runners).await;
        assert_eq!(
            its.probe_local_port(port),
            Ok(false),
            "its runner can't say so"
        );
    }
    assert_eq!(asks().await, None);
    drop(script);

    let _again = runners.runtime().start_script(spec).await.unwrap();
    meh_testing::until(asks, Option::is_some).await;
    runners.shutdown_all().await;
    let serves = async || its.probe_local_port(port).unwrap();
    meh_testing::until(serves, |serves| !serves).await;
}

#[cfg(target_os = "macos")]
async fn does_nothing(_: &Arc<Runners>) {}

#[cfg(target_os = "linux")]
struct DoesNothing(rustix::process::Pid);

#[cfg(target_os = "linux")]
impl Drop for DoesNothing {
    fn drop(&mut self) {
        let _ = rustix::process::kill_process(self.0, rustix::process::Signal::CONT);
    }
}

#[cfg(target_os = "linux")]
async fn does_nothing(runners: &Arc<Runners>) -> DoesNothing {
    use rustix::process::{Pid, Signal, kill_process};
    let runner = runners.runtime().runners()[0];
    let pid = Pid::from_raw(runner.cast_signed()).unwrap();
    let busy = DoesNothing(pid);
    kill_process(pid, Signal::STOP).unwrap();
    let state = async || {
        let its = fs::read_to_string(format!("/proc/{runner}/stat")).unwrap();
        its.rsplit_once(") ").unwrap().1.starts_with('T')
    };
    meh_testing::until(state, |is_stopped| *is_stopped).await;
    busy
}
