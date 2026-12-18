use super::{
    commands::Setup,
    confirm,
    out::Out,
    reach::{app_folder, not_set_up},
};
use crate::{
    config::{self, Config, JoinError, Role},
    door,
    home::Home,
    log, now_ms,
    problem::{Exit, Problem, Reason, Result},
    service,
};
use meh_link::{
    client::{self, ClientError},
    keys::{DeviceKey, replace_private},
    listen,
    pairing::{Code, DeviceKind, Introduction},
    release::VERSION,
};
use meh_proto::id::DeviceId;
use serde_json::{Value, json};
use std::{
    net::{IpAddr, SocketAddr},
    os::unix::fs::PermissionsExt,
    time::Duration,
};

pub async fn run(what: Setup, out: Out) -> Result<()> {
    let home = config::home();
    match what {
        Setup::Gateway {
            code,
            listen,
            leave,
        } => {
            service::not_as_root()?;
            let mut config = Config::load(&home)?;
            leave_if_lost(&home, &mut config, leave).await?;
            let was = config.role.clone();
            config.become_gateway(&home, listen).map_err(taken)?;
            if config.role != was || !is_already_up(&home).await {
                start_service(&home, out)?;
            }
            show_gateway(&home, &config, code, out).await
        }
        Setup::Join {
            address,
            code,
            script,
            leave,
        } => {
            let given = address.as_deref().and_then(client::read_invitation);
            let code = code.or_else(|| given.as_ref().and_then(|(_, code)| code.clone()));
            if script.is_some() && code.is_none() {
                return Err(no_code());
            }
            let address = match given {
                Some((addresses, _)) => Some(the_one_that_answers(addresses).await?),
                None => None,
            };
            if let Some(name) = script {
                let address = address.ok_or_else(which_gateway)?;
                return join_as_script(&address, code, &name, out).await;
            }
            join_as_computer(&home, address, code, leave, out).await
        }
        Setup::Code => show_code(&home, out).await,
        Setup::Reset { yes } => reset(&home, yes, out),
        Setup::Uninstall {
            yes,
            delete_threads,
        } => uninstall(&home, yes, delete_threads, out),
    }
}

fn taken(error: JoinError) -> Problem {
    match error {
        JoinError::Taken(gateway) => belongs_to(gateway, true),
        other => other.to_string().into(),
    }
}

fn belongs_to(gateway: String, answers: bool) -> Problem {
    Problem::from(format!("this device already belongs to {gateway}"))
        .because(Reason::HasAnotherGateway { gateway, answers })
        .hint("meh setup reset, to leave it first")
}

async fn leave_to_join(home: &Home, config: &mut Config, leave: bool) -> Result<()> {
    if leave && who_it_cuts_off(&config.role, now_ms()).is_none() {
        service::remove(home)?;
        return Ok(config.leave(home)?);
    }
    leave_if_lost(home, config, leave).await
}

async fn leave_if_lost(home: &Home, config: &mut Config, leave: bool) -> Result<()> {
    use std::io::IsTerminal as _;
    let Role::Worker { paired, .. } = &config.role else {
        return Ok(());
    };
    let name = paired.gateway_name.clone();
    if !config.has_lost_its_gateway(home).await? {
        return Err(belongs_to(name, true));
    }
    if !leave && !std::io::stdin().is_terminal() {
        return Err(lost(name));
    }
    let question = format!(
        "This device belongs to {name}, which doesn't answer. Leave it? Its threads stay on this device"
    );
    if !confirm(&question, leave)? {
        return Err(belongs_to(name, false));
    }
    service::remove(home)?;
    Ok(config.leave(home)?)
}

fn lost(gateway: String) -> Problem {
    Problem::from(format!(
        "this device belongs to {gateway}, which doesn't answer"
    ))
    .because(Reason::HasAnotherGateway {
        gateway,
        answers: false,
    })
    .hint("meh setup reset, to leave it, and then this again")
}

fn cant_reach(tried: &[String]) -> Problem {
    let own = listen::addresses(&[], 0);
    Problem::unreachable(format!("can't reach {}", tried.join(" or "))).detail(why_not(
        tried,
        &own,
        cfg!(target_os = "macos"),
    ))
}

fn why_not(tried: &[String], own: &[SocketAddr], is_mac: bool) -> String {
    let is_tailnet = |address: &String| client::is_on_a_tailnet(address);
    let only = |of: &dyn Fn(&IpAddr) -> bool| {
        let read = |address: &String| address.parse::<SocketAddr>().ok();
        tried
            .iter()
            .all(|it| read(it).is_some_and(|it| of(&it.ip())))
    };
    if only(&IpAddr::is_loopback) {
        return "That gateway only answers on its own device. Put both on one network, or on Tailscale."
            .to_owned();
    }
    match (
        tried.iter().any(is_tailnet),
        own.iter().any(|it| is_tailnet(&it.to_string())),
    ) {
        (true, false) => {
            "Your gateway is on Tailscale and this device isn't. Install Tailscale here, then try again."
        }
        (true, true) => {
            "Both are on Tailscale, so check that your gateway is on, and that Tailscale lets this device connect to it."
        }
        (false, _) if is_mac => {
            "Put both on one network, or on Tailscale. If they are, see if macOS lets mehd use your network: System Settings, Privacy & Security, Local Network."
        }
        (false, _) => {
            "Put both on one network, or on Tailscale. If they are, a firewall may be in the way."
        }
    }
    .to_owned()
}

async fn the_one_that_answers(mut addresses: Vec<String>) -> Result<String> {
    for at in 0..addresses.len() {
        if client::can_reach(&addresses[at..=at]).await {
            return Ok(addresses.swap_remove(at));
        }
    }
    Err(cant_reach(&addresses).hint("the same command again, once it's there"))
}

fn no_code() -> Problem {
    Problem::usage("a script needs a code to join with")
        .hint("meh setup code, on your gateway, or Settings, Devices in the app")
}

fn which_gateway() -> Problem {
    Problem::usage("which gateway?").hint("meh setup join <address>")
}

async fn show_gateway(home: &Home, config: &Config, code: Option<Code>, out: Out) -> Result<()> {
    let status = wait_for(home).await?;
    let addresses = status["gateway"].as_array().into_iter().flatten();
    let addresses: Vec<_> = addresses.filter_map(Value::as_str).collect();
    if addresses.is_empty() {
        return Err("mehd is running, but isn't listening anywhere".into());
    }
    let is_alone = addresses.iter().all(|a| a.starts_with("127."));
    let ways: Vec<_> = addresses.iter().map(ToString::to_string).collect();
    let link = match code {
        Some(known_to_the_app) => {
            let code = known_to_the_app.reveal();
            owner(home, "offer", json!({"code": code})).await?;
            client::invitation(&ways, code)
        }
        None => {
            let new = owner(home, "code", Value::Null).await?;
            client::invitation(&ways, new["code"].as_str().unwrap_or_default())
        }
    };
    let name = &config.name;
    if is_alone {
        out.say(format!("{name} is a gateway now, but only an app on this device can connect. It isn't on a private network"));
        out.say("To let others in, install Tailscale here, then run: meh setup code");
        out.say("To use a public address anyway, run: meh setup gateway --listen <address>");
        out.say(format!(
            "\nFor an app on this device, paste this link into it:\n\n  {link}\n"
        ));
    } else {
        out.say(format!(
            "{name} is a gateway now. Paste this link into meh:\n\n  {link}\n"
        ));
        out.say("It works once, for 10 minutes. For a new one, run: meh setup code");
    }
    out.data(&json!({"gateway": config.name, "addresses": addresses, "link": link}));
    Ok(())
}

async fn join_as_computer(
    home: &Home,
    address: Option<String>,
    code: Option<Code>,
    leave: bool,
    out: Out,
) -> Result<()> {
    service::not_as_root()?;
    let mut config = Config::load(home)?;
    let tried = match &config.role {
        Role::Joining { address } => Some(address.clone()),
        _ => None,
    };
    let address = address.or(tried).ok_or_else(which_gateway)?;
    if matches!(config.role, Role::Worker { .. }) {
        let at = client::read_address(&address);
        if !client::can_reach(std::slice::from_ref(&at)).await {
            return Err(cant_reach(&[at]));
        }
        if config.still_belongs_at(home, &at).await? {
            return bring_back(home, &config, out).await;
        }
        leave_to_join(home, &mut config, leave).await?;
    }
    join(home, &mut config, &address, code.as_ref()).await?;
    start_service(home, out)?;
    let gateway = config.belongs_to().unwrap_or_default();
    out.say(format!("Joined {gateway} as {}", config.name));
    out.data(&json!({"gateway": gateway, "name": config.name, "device": config.device}));
    Ok(())
}

async fn bring_back(home: &Home, config: &Config, out: Out) -> Result<()> {
    let status = owner(home, "status", Value::Null).await;
    if !status.is_ok_and(|status| status["linked"] == true) {
        start_service(home, out)?;
    }
    let gateway = config.belongs_to().unwrap_or_default();
    out.say(format!("{} still belongs to {gateway}", config.name));
    out.data(&json!({"gateway": gateway, "name": config.name, "device": config.device}));
    Ok(())
}

pub async fn join(
    home: &Home,
    config: &mut Config,
    address: &str,
    code: Option<&Code>,
) -> Result<()> {
    let show = |code: &str| {
        eprintln!("In meh, go to Settings, Devices, Add device, and enter this code: {code}");
        eprintln!("Waiting. The code works once, for 10 minutes");
    };
    let joined = config.join(home, address, code, show).await;
    joined.map_err(|error| match error {
        JoinError::Client(ClientError::Unreachable { .. }) => {
            let tried = [client::read_address(address)];
            cant_reach(&tried).hint("meh setup join, once it's there")
        }
        other => taken(other),
    })
}

async fn join_as_script(address: &str, code: Option<Code>, name: &str, out: Out) -> Result<()> {
    let folder = app_folder();
    let settings = folder.join("app.json");
    if settings.exists() {
        let why = format!("{} belongs to a client already", folder.display());
        return Err(Problem::refused(why)
            .detail("A script needs a folder of its own, for its key.")
            .hint("the same command with MEH_APP_HOME set to a new folder"));
    }
    let code = code.ok_or_else(no_code)?;
    std::fs::create_dir_all(&folder)?;
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
    let key = DeviceKey::renew(&folder.join("device.key"))?;
    let introduction = Introduction {
        id: DeviceId::made_at(now_ms()),
        key: key.public(),
        name: name.to_owned(),
        kind: DeviceKind::Script,
    };
    let device = introduction.id;
    let joined = client::pair(address, &code, false, introduction).await;
    let (paired, another_name) = joined.map_err(|error| super::reach::problem(error, false))?;
    let gateway = paired.gateway_name.clone();
    let settings_text = serde_json::to_vec_pretty(&json!({"device": device, "paired": paired}));
    let settings_text = settings_text.map_err(|error| error.to_string())?;
    replace_private(&settings, &settings_text)?;
    let name = another_name.unwrap_or_else(|| name.to_owned());
    let folder = folder.display();
    out.say(format!(
        "Joined {gateway} as the script {name}. Its key is in {folder}"
    ));
    out.say(format!("Commands act as it with MEH_APP_HOME={folder}"));
    out.data(&json!({
        "gateway": gateway, "name": name, "device": device, "folder": folder.to_string(),
    }));
    Ok(())
}

async fn show_code(home: &Home, out: Out) -> Result<()> {
    match Config::load(home)?.role {
        Role::Gateway { .. } => {}
        Role::Worker { .. } => {
            return Err(Problem::from("this device isn't a gateway")
                .hint("the same command on your gateway, or Settings, Devices in the app"));
        }
        Role::Undecided | Role::Joining { .. } => return Err(not_set_up()),
    }
    let new = owner(home, "code", Value::Null).await?;
    let code = new["code"].as_str().unwrap_or_default();
    let ways = new["addresses"].as_array().into_iter().flatten();
    let ways: Vec<_> = ways.filter_map(Value::as_str).map(str::to_owned).collect();
    let link = client::invitation(&ways, code);
    out.say(format!("{link}\n"));
    out.say("Paste it into meh on another device. It works once, for 10 minutes.");
    out.data(&json!({
        "link": link, "code": code, "addresses": new["addresses"],
        "expires_ms": new["expires_ms"],
    }));
    Ok(())
}

fn reset(home: &Home, yes: bool, out: Out) -> Result<()> {
    let mut config = Config::load(home)?;
    let Some(name) = config.belongs_to().map(str::to_owned) else {
        return Err("this device hasn't joined a gateway".into());
    };
    let is_gateway = matches!(config.role, Role::Gateway { .. });
    if !confirm(&before_leaving(&name, &config.role, now_ms()), yes)? {
        return Ok(());
    }
    service::remove(home)?;
    config.role = Role::Undecided;
    config.save(home)?;
    if is_gateway {
        out.say("meh: done. To make this device your gateway again, with the settings it had, run: meh setup gateway");
        out.say("Joining another gateway deletes those settings");
    } else {
        out.say("meh: done. Remove this device in the app too, under Settings, Devices");
    }
    out.data(&json!({"left": name}));
    Ok(())
}

fn uninstall(home: &Home, yes: bool, delete_threads: bool, out: Out) -> Result<()> {
    let role = Config::load(home).map_or_else(|_| Role::Undecided, |config| config.role);
    if !confirm(&before_uninstalling(&role, now_ms()), yes)? {
        return Ok(());
    }
    let program = service::program()?;
    service::remove(home)?;
    let _ = std::fs::remove_dir_all(home.0.join("agents"));
    if let Some(folder) = program.parent() {
        for name in ["meh", "mehd"] {
            let path = folder.join(name);
            let is_ours = path.canonicalize().is_ok_and(|real| real == program);
            if is_ours {
                std::fs::remove_file(path)?;
            }
        }
    }
    let folder = home.0.display();
    let (kept, all) = match role {
        Role::Gateway { .. } => (
            "Your threads and your gateway's settings",
            "thread, worktree, sign-in and gateway setting",
        ),
        _ => ("Your threads", "thread, worktree and sign-in"),
    };
    out.say(format!("meh: removed. {kept} are still in {folder}"));
    if let Role::Worker { paired, .. } = &role {
        out.say(format!(
            "If {} still lists this device, remove it in the app, under Settings, Devices",
            paired.gateway_name
        ));
    }
    let question = format!("Also delete every {all} in {folder}? Work that isn't pushed is lost");
    let may_ask = !yes;
    let is_deleted = delete_threads || (may_ask && confirm(&question, false)?);
    if is_deleted {
        std::fs::remove_dir_all(&home.0)?;
        out.say("meh: deleted");
    }
    out.data(&json!({"removed": true, "deleted_threads": is_deleted}));
    Ok(())
}

fn before_uninstalling(role: &Role, now: u64) -> String {
    match who_it_cuts_off(role, now) {
        Some(who) => format!("Remove meh from this device? {who}"),
        None => "Remove meh from this device".to_owned(),
    }
}

fn before_leaving(name: &str, role: &Role, now: u64) -> String {
    let leaves =
        format!("Leave {name}? Its threads stay on this device, but nothing can reach them");
    match (role, who_it_cuts_off(role, now)) {
        (Role::Gateway { .. }, Some(who)) => format!("Reset this device? {who}"),
        (_, Some(who)) => format!("{leaves}. {who}"),
        (_, None) => leaves,
    }
}

fn who_it_cuts_off(role: &Role, now: u64) -> Option<String> {
    match role {
        Role::Gateway { .. } => Some("It's your gateway, so your clients and other devices can't connect without it. To keep them connected, first make another device the gateway, under Settings, Devices in the app".to_owned()),
        Role::Worker {
            paired,
            hosted: Some(hosted),
        } if now < hosted.until_ms => Some(format!(
            "It was your gateway before {}, and still tells your devices where to go. Any that haven't connected since then have to be added again",
            paired.gateway_name
        )),
        _ => None,
    }
}

pub async fn start(out: Out) -> Result<()> {
    let home = config::home();
    if Config::load(&home)?.belongs_to().is_none() {
        return Err(not_set_up());
    }
    start_service(&home, out)?;
    let status = wait_for(&home).await?;
    out.data(&json!({
        "running": true, "name": status["name"], "release": status["release"],
    }));
    Ok(())
}

pub fn stop(out: Out) -> Result<()> {
    service::remove(&config::home())?;
    out.say("meh: stopped. To start it again, run: meh start");
    out.data(&json!({"running": false}));
    Ok(())
}

fn start_service(home: &Home, out: Out) -> Result<()> {
    let user = std::env::var("USER").unwrap_or_else(|_| "you".to_owned());
    let started = service::start(&service::program()?, home);
    match started.map_err(|error| couldnt_start(&error.to_string()))? {
        service::Started::Service => {
            out.say(format!(
                "Installed as a service for {user}, which starts by itself"
            ));
        }
        service::Started::UntilLogout { command } => {
            out.say(format!("Installed as a service for {user}"));
            out.say(format!(
                "It stops when you log out. To keep it running, run: {command}"
            ));
        }
        service::Started::ByItself => {
            out.say("Started. This system has no systemd, so after a restart run: meh start");
        }
    }
    Ok(())
}

fn couldnt_start(why: &str) -> Problem {
    let why = why.to_owned();
    Problem::new(Exit::NotStarted, format!("couldn't start mehd: {why}"))
        .because(Reason::DidntStart { why: Some(why) })
}

async fn is_already_up(home: &Home) -> bool {
    let status = owner(home, "status", Value::Null).await;
    status.is_ok_and(|status| status["gateway"].is_array() && is_worth_keeping(&status))
}

fn is_worth_keeping(status: &Value) -> bool {
    let is_busy = status["running"]
        .as_u64()
        .is_some_and(|running| running > 0);
    is_up(status) && (is_busy || status["release"] == VERSION)
}

async fn wait_for(home: &Home) -> Result<Value> {
    for _ in 0..100 {
        let status = owner(home, "status", Value::Null).await;
        if let Ok(status) = status
            && is_up(&status)
        {
            return Ok(status);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let why = last_words(&log::latest(home, 64 * 1024));
    let text = why.as_ref().map_or_else(
        || "mehd didn't start".to_owned(),
        |why| format!("mehd didn't start: {why}"),
    );
    Err(Problem::unreachable(text)
        .because(Reason::DidntStart { why })
        .detail(format!("Its log is {}", log::file(home).display()))
        .hint("meh logs, or meh doctor"))
}

fn is_up(status: &Value) -> bool {
    status["gateway"]
        .as_array()
        .is_none_or(|addresses| !addresses.is_empty())
}

fn last_words(log: &str) -> Option<String> {
    let last = log.lines().rev().find(|line| !line.trim().is_empty())?;
    let why = last.strip_prefix("mehd: ")?.trim_end_matches('.');
    Some(why.to_owned())
}

pub async fn owner(home: &Home, method: &'static str, params: Value) -> Result<Value> {
    let socket = home.0.join("run/mehd.sock");
    let asked = meh_telemetry::blocking(move || door::ask(&socket, None, method, params));
    asked.await.map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{adapter::Work, config::Hosted};
    use meh_link::{client::Paired, pairing::Bytes};
    use meh_proto::id::ThreadId;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn a_daemon_that_gave_up_says_why() {
        let log = "mehd: an older problem\n2026-12-15T18:05:24Z ERROR couldn't start\nmehd: another program already uses port 7433\n\n";
        assert_eq!(
            last_words(log).as_deref(),
            Some("another program already uses port 7433")
        );
        assert_eq!(
            last_words("mehd: an older problem\n2026-12-15T18:05:24Z  INFO started\n"),
            None
        );
        assert_eq!(last_words(""), None);
    }

    #[test]
    fn a_gateway_that_works_is_only_restarted_when_its_old_and_idle() {
        let status = |release: &str, running: u64| json!({"gateway": ["127.0.0.1:7433"], "release": release, "running": running});
        assert!(is_worth_keeping(&status(VERSION, 0)));
        assert!(is_worth_keeping(&status("0.0.1", 2)));
        assert!(!is_worth_keeping(&status("0.0.1", 0)));
        let deaf = json!({"gateway": [], "release": VERSION, "running": 0});
        assert!(!is_worth_keeping(&deaf));
    }

    #[test]
    fn a_computer_that_belongs_somewhere_says_how_to_leave() {
        let problem = taken(JoinError::Taken("atlas".to_owned()));
        assert_eq!(problem.exit, Exit::Failed);
        assert_eq!(
            problem.to_string(),
            "this device already belongs to atlas\n  Try: meh setup reset, to leave it first"
        );
        let reason = |answers| {
            let gateway = "atlas".to_owned();
            Some(Reason::HasAnotherGateway { gateway, answers })
        };
        assert_eq!(problem.reason, reason(true));
        assert_eq!(lost("atlas".to_owned()).reason, reason(false));
    }

    #[test]
    fn a_computer_whose_gateway_is_lost_says_how_to_go_on() {
        assert_eq!(
            lost("atlas".to_owned()).to_string(),
            "this device belongs to atlas, which doesn't answer\n  Try: meh setup reset, to leave it, and then this again"
        );
    }

    #[test]
    fn uninstalling_and_leaving_say_who_they_cut_off() {
        let worker = |until_ms: Option<u64>| Role::Worker {
            paired: Box::new(Paired {
                device: DeviceId::made_at(1),
                gateway: DeviceId::made_at(2),
                gateway_key: DeviceKey::generate().public(),
                gateway_name: "atlas".into(),
                addresses: vec![],
                certificate: Bytes(vec![]),
            }),
            hosted: until_ms.map(|until_ms| Hosted {
                listen: vec![],
                port: 7433,
                until_ms,
            }),
        };
        let gateway = Role::Gateway {
            listen: vec![],
            port: 7433,
            from: None,
            to: None,
        };
        let plain = "Remove meh from this device";
        assert_eq!(before_uninstalling(&Role::Undecided, 5), plain);
        assert_eq!(before_uninstalling(&worker(None), 5), plain);
        assert_eq!(before_uninstalling(&worker(Some(5)), 5), plain);
        let asked = before_uninstalling(&gateway, 5);
        assert!(asked.contains("It's your gateway"), "{asked}");
        let asked = before_uninstalling(&worker(Some(6)), 5);
        assert!(asked.contains("your gateway before atlas"), "{asked}");

        let leaves = "Leave atlas? Its threads stay on this device, but nothing can reach them";
        assert_eq!(before_leaving("atlas", &worker(None), 5), leaves);
        let asked = before_leaving("atlas", &worker(Some(6)), 5);
        assert!(asked.starts_with(leaves), "{asked}");
        assert!(asked.contains("your gateway before atlas"), "{asked}");
        let asked = before_leaving("itself", &gateway, 5);
        assert!(
            asked.starts_with("Reset this device? It's your gateway"),
            "{asked}"
        );
    }

    #[test]
    fn says_why_a_gateway_cant_be_reached() {
        let at = |all: &[&str]| all.iter().map(|it| (*it).to_owned()).collect::<Vec<_>>();
        let own = |all: &[&str]| all.iter().map(|it| it.parse().unwrap()).collect::<Vec<_>>();
        let tailnet = at(&["100.101.2.3:7433", "192.168.1.24:7433"]);
        let home = own(&["192.168.7.2:0", "127.0.0.1:0"]);
        let why = why_not(&tailnet, &home, false);
        assert!(why.contains("Install Tailscale here"), "{why}");
        let why = why_not(&tailnet, &own(&["100.101.2.9:0"]), false);
        assert!(why.starts_with("Both are on Tailscale"), "{why}");
        let lan = at(&["192.168.1.24:7433"]);
        assert!(why_not(&lan, &home, false).contains("firewall"));
        assert!(why_not(&lan, &home, true).contains("Local Network"));
        let named = at(&["maximus:7433"]);
        assert!(why_not(&named, &home, false).contains("one network"));
        let itself = at(&["127.0.0.1:7433"]);
        assert!(why_not(&itself, &home, false).contains("only answers on its own device"));
    }

    struct NoTools;

    impl crate::adapter::Host for NoTools {
        fn tools(&self) -> Value {
            json!([])
        }
        fn call(&self, _: ThreadId, _: String, _: Value) -> Work<Value> {
            Box::pin(async { Value::Null })
        }
        fn tool_done(&self, _: ThreadId) -> Work<()> {
            Box::pin(async {})
        }
    }

    #[tokio::test]
    async fn setting_up_waits_until_mehd_listens() {
        let dir = std::env::temp_dir().join(format!("meh-cli-{:x}", rand::random::<u64>()));
        let door = door::Door::new(&dir.join("run"), "/opt/meh/meh".into());
        let asked = Arc::new(AtomicUsize::new(0));
        let owner: door::Owner = Arc::new(move |_, _| {
            let listening = match asked.fetch_add(1, Ordering::Relaxed) {
                0 | 1 => json!([]),
                _ => json!(["127.0.0.1:7433"]),
            };
            Box::pin(async move { Ok(json!({"gateway": listening})) })
        });
        door.open(Arc::new(NoTools), owner).await.unwrap();
        let status = wait_for(&Home(dir.clone())).await.unwrap();
        assert_eq!(status["gateway"], json!(["127.0.0.1:7433"]));
        assert!(is_up(&json!({"gateway": null})));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
