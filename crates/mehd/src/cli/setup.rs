use super::{
    commands::{Listen, Setup},
    confirm,
    gateway_client::{app_folder, not_set_up, way},
    out::Out,
    service::{is_already_up, owner, say_started, start_service, wait_for},
};
use crate::{
    cli_error::{CliError, ErrorReason, Result},
    gateway_transfer, now_ms, service,
};
use meh_daemon_common::{
    config::{self, Config, JoinError, Role},
    home::Home,
};
use meh_link::{
    client::{self, ClientError},
    copy::CHECK_ITS_THERE,
    keys::{DeviceKey, replace_private},
    listen::{self, Through},
    pairing::{Code, DeviceKind, Introduction},
};
use meh_proto::id::DeviceId;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;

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
            let listen = Listen::named(&listen).map_err(CliError::usage)?;
            config.become_gateway(&home, listen).map_err(taken)?;
            if config.role != was || !is_already_up(&home).await {
                say_started(&start_service(&home)?, out);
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
                Some((addresses, _)) => {
                    let finding = the_one_that_answers(addresses);
                    Some(out.during("Looking for your gateway", finding).await?)
                }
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

fn taken(error: JoinError) -> CliError {
    match error {
        JoinError::Taken(gateway) => belongs_to(gateway, true),
        other => other.to_string().into(),
    }
}

fn belongs_to(gateway: String, answers: bool) -> CliError {
    CliError::from(format!("this device already belongs to {gateway}"))
        .because(ErrorReason::HasAnotherGateway { gateway, answers })
        .hint("meh setup reset, to leave it first")
}

async fn leave_to_join(home: &Home, config: &mut Config, leave: bool) -> Result<()> {
    if leave && who_it_cuts_off(&config.role, now_ms()).is_none() {
        service::remove(home)?;
        return Ok(gateway_transfer::leave_gateway(config, home)?);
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
        "This device belongs to {name}, which isn't responding. Leave it? Its threads stay on this device"
    );
    if !confirm(&question, leave)? {
        return Err(belongs_to(name, false));
    }
    service::remove(home)?;
    Ok(gateway_transfer::leave_gateway(config, home)?)
}

fn lost(gateway: String) -> CliError {
    CliError::from(format!(
        "this device belongs to {gateway}, which doesn't answer"
    ))
    .because(ErrorReason::HasAnotherGateway {
        gateway,
        answers: false,
    })
    .hint("meh setup reset, to leave it, and then this again")
}

fn cant_reach(tried: &[String]) -> CliError {
    let own = listen::entrances(&[], 0);
    let is_on_a_vpn = own.iter().any(|it| it.through == Through::Vpn);
    CliError::unreachable(format!("can't reach {}", tried.join(" or "))).detail(why_not(
        tried,
        is_on_a_vpn,
        cfg!(target_os = "macos"),
    ))
}

fn why_not(tried: &[String], is_on_a_vpn: bool, is_mac: bool) -> String {
    if tried.iter().all(|address| listen::is_itself(address)) {
        return "That gateway only accepts local connections. Put both devices on the same network or VPN."
            .to_owned();
    }
    let otherwise = match is_on_a_vpn {
        true => "If it is",
        false => "If your gateway is on a VPN, connect this device too. Otherwise",
    };
    let wall = match is_mac {
        true => {
            "see if macOS lets mehd use your network: System Settings, Privacy & Security, Local Network"
        }
        false => "a firewall may be in the way",
    };
    format!("{CHECK_ITS_THERE}. {otherwise}, {wall}.")
}

async fn the_one_that_answers(mut addresses: Vec<String>) -> Result<String> {
    for at in 0..addresses.len() {
        if client::can_reach(&addresses[at..=at]).await {
            return Ok(addresses.swap_remove(at));
        }
    }
    Err(cant_reach(&addresses).hint("the same command again, once it's there"))
}

fn no_code() -> CliError {
    CliError::usage("a script needs a code to join with")
        .hint("meh setup code, on your gateway, or Settings, Devices in the app")
}

fn which_gateway() -> CliError {
    CliError::usage("which gateway?").hint("meh setup join <address>")
}

async fn show_gateway(home: &Home, config: &Config, code: Option<Code>, out: Out) -> Result<()> {
    let status = out.during("Starting your gateway", wait_for(home)).await?;
    let addresses = status["gateway"].as_array().into_iter().flatten();
    let addresses: Vec<_> = addresses.filter_map(Value::as_str).collect();
    if addresses.is_empty() {
        return Err("mehd is running, but isn't listening anywhere".into());
    }
    let is_alone = addresses.iter().all(|address| listen::is_itself(address));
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
        out.say("To allow other devices to connect, put it on a VPN such as Tailscale or WireGuard, then run: meh setup code");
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
            return bring_back(home, &mut config, at, out).await;
        }
        leave_to_join(home, &mut config, leave).await?;
    }
    let joining = join(home, &mut config, &address, code.as_ref());
    match code {
        Some(_) => out.during("Joining your gateway", joining).await?,
        None => joining.await?,
    }
    let started = start_service(home)?;
    let gateway = config.belongs_to().unwrap_or_default();
    out.done(format!("Joined {gateway} as {}", config.name));
    say_started(&started, out);
    out.data(&json!({"gateway": gateway, "name": config.name, "device": config.device}));
    Ok(())
}

async fn bring_back(home: &Home, config: &mut Config, at: String, out: Out) -> Result<()> {
    let status = owner(home, "status", Value::Null).await;
    if !status.is_ok_and(|status| status["linked"] == true) {
        if let Role::Worker { paired, .. } = &mut config.role {
            paired.is_now_at(at);
        }
        config.save(home)?;
        say_started(&start_service(home)?, out);
    }
    let gateway = config.belongs_to().unwrap_or_default();
    out.done(format!("{} still belongs to {gateway}", config.name));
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
        eprintln!("In meh, approve this device and type this code: {code}");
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
        return Err(CliError::refused(why)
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
    let joined = client::pair(address, &code, introduction).await;
    let (paired, another_name) =
        joined.map_err(|error| super::gateway_client::problem(error, false))?;
    let gateway = paired.gateway_name.clone();
    let settings_text = serde_json::to_vec_pretty(&json!({"device": device, "paired": paired}));
    let settings_text = settings_text.map_err(|error| error.to_string())?;
    replace_private(&settings, &settings_text)?;
    let name = another_name.unwrap_or_else(|| name.to_owned());
    let folder = folder.display();
    out.say(format!(
        "Joined {gateway} as the script {name}. Its key is in {folder}"
    ));
    out.say(match is_what_meh_uses()? {
        true => "meh uses it here from now on".to_owned(),
        false => format!("Commands act as it with MEH_APP_HOME={folder}"),
    });
    out.data(&json!({
        "gateway": gateway, "name": name, "device": device, "folder": folder.to_string(),
    }));
    Ok(())
}

fn is_what_meh_uses() -> Result<bool> {
    let is_elsewhere = std::env::var_os("MEH_APP_HOME").is_some();
    Ok(!is_elsewhere && way()?.is_some_and(|way| !way.gateway_is_here))
}

async fn show_code(home: &Home, out: Out) -> Result<()> {
    match Config::load(home)?.role {
        Role::Gateway { .. } => {}
        Role::Worker { .. } => {
            return Err(CliError::from("this device isn't a gateway")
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
        out.say("meh: done. Remove this device in the app too, under Settings > Devices");
    }
    out.data(&json!({"left": name}));
    Ok(())
}

fn uninstall(home: &Home, yes: bool, delete_threads: bool, out: Out) -> Result<()> {
    let role = Config::load(home).map_or(Role::Undecided, |config| config.role);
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
            "If {} still lists this device, remove it in the app, under Settings > Devices",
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
        Role::Gateway { .. } => Some("It's your gateway, so your clients and other devices can't connect without it. To keep them connected, first make another device the gateway, under Settings > Devices in the app".to_owned()),
        Role::Worker {
            paired,
            hosted: Some(hosted),
        } if now < hosted.until_ms => Some(format!(
            "This device was your gateway before {} and still redirects other devices. Any that haven't connected since then will need to be added again",
            paired.gateway_name
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli_error::ExitCode;
    use meh_daemon_common::config::Hosted;
    use meh_link::{client::Paired, pairing::Bytes};

    #[test]
    fn a_computer_that_belongs_somewhere_says_how_to_leave() {
        let problem = taken(JoinError::Taken("atlas".to_owned()));
        assert_eq!(problem.exit, ExitCode::Failed);
        assert_eq!(
            problem.to_string(),
            "this device already belongs to atlas\n  Try: meh setup reset, to leave it first"
        );
        let reason = |answers| {
            let gateway = "atlas".to_owned();
            Some(ErrorReason::HasAnotherGateway { gateway, answers })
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
        let afar = at(&["10.8.0.2:7433", "192.168.1.24:7433"]);
        let without = why_not(&afar, false, false);
        assert!(
            without.contains("on a VPN, connect this device too."),
            "{without}"
        );
        let with = why_not(&afar, true, false);
        assert!(
            with.contains("same network or VPN") && !with.contains("connect"),
            "{with}"
        );
        assert!(with.contains("firewall"), "{with}");
        assert!(why_not(&afar, true, true).contains("Local Network"));
        let named = at(&["maximus:7433"]);
        assert!(why_not(&named, false, false).contains("same network"));
        let itself = at(&["127.0.0.1:7433"]);
        assert!(why_not(&itself, false, false).contains("only accepts local connections"));
    }
}
