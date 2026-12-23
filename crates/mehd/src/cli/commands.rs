use super::manual;
use clap::{Args, Parser, Subcommand};
use meh_link::{pairing::Code, release::VERSION};
use std::{net::IpAddr, str::FromStr};

const LISTEN: &str = "Listen on this address only, not on the local network and VPNs it finds. auto finds them again";
const FINDS_THEM: &str = "auto";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listen {
    WhereItCan,
    At(IpAddr),
}

impl FromStr for Listen {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        if text == FINDS_THEM {
            return Ok(Self::WhereItCan);
        }
        let ip = text.parse().map(Self::At);
        ip.map_err(|_| format!("it's an IP address, or {FINDS_THEM}"))
    }
}

impl Listen {
    pub fn named(all: &[Self]) -> Result<Option<Vec<IpAddr>>, String> {
        let ips = all.iter().filter_map(|it| match it {
            Self::At(ip) => Some(*ip),
            Self::WhereItCan => None,
        });
        let ips: Vec<_> = ips.collect();
        if !ips.is_empty() && ips.len() < all.len() {
            return Err(format!(
                "--listen takes {FINDS_THEM} or addresses, not both"
            ));
        }
        Ok((!all.is_empty()).then_some(ips))
    }
}

#[derive(Parser)]
#[command(
    name = "meh",
    version = VERSION,
    disable_help_subcommand = true,
    override_help = manual::HELP
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[arg(help = "Answer in JSON", long, global = true)]
    pub json: bool,
}

#[derive(Parser)]
#[command(name = "mehd", version = VERSION, override_help = manual::SERVICE)]
pub struct Service {
    #[command(flatten)]
    pub run: Run,
}

#[derive(Args, Default)]
pub struct Run {
    #[arg(help = "Run as a gateway", long)]
    pub gateway: bool,
    #[arg(
        help = "Join a gateway, then run",
        long,
        value_name = "ADDRESS",
        conflicts_with = "gateway"
    )]
    pub join: Option<String>,
    #[arg(help = "The one-time code from the app", long)]
    pub code: Option<Code>,
    #[arg(
        help = LISTEN,
        long,
        value_name = "ADDRESS",
        requires = "gateway"
    )]
    pub listen: Vec<Listen>,
}

#[derive(Subcommand)]
pub enum Command {
    #[command(about = "List your devices, and suspend, resume or remove one")]
    Device {
        #[command(subcommand)]
        what: Option<Device>,
    },

    #[command(about = "See how this device is doing, and what's wrong. The same as meh alone")]
    Status,
    #[command(about = "Check that everything works, and what to do if it doesn't")]
    Doctor {
        #[arg(help = "Another device of yours. Defaults to this one")]
        device: Option<String>,
        #[arg(help = "Print a report to share, without secrets in it", long)]
        report: bool,
    },
    #[command(about = "Show mehd's log on this device")]
    Logs {
        #[arg(help = "Keep following the log", long, short)]
        follow: bool,
        #[arg(help = "How many lines", long, short = 'n', default_value_t = 50)]
        lines: usize,
    },
    #[command(about = "Update meh, if there's anything newer")]
    Update {
        #[arg(
            help = "Another device of yours. Defaults to this one",
            conflicts_with = "all"
        )]
        device: Option<String>,
        #[arg(help = "Every device with an update waiting", long)]
        all: bool,
        #[arg(help = "Just check, don't install", long)]
        check: bool,
        #[arg(help = "Install a build you made on all your devices, from the folder that mise install-meh put it in", long, value_name = "FOLDER", conflicts_with_all = ["device", "all", "check"])]
        from: Option<std::path::PathBuf>,
    },
    #[command(about = "Start mehd in the background, or restart it")]
    Start,
    #[command(about = "Stop mehd, and don't start it again")]
    Stop,
    #[command(about = "Stop mehd and start it again")]
    Restart,
    #[command(about = "Show what your devices did, newest last")]
    Audit {
        #[arg(help = "How many lines", long, short = 'n', default_value_t = 50)]
        limit: u32,
    },

    #[command(about = "Set this device up, or take meh off it")]
    Setup {
        #[command(subcommand)]
        what: Option<Setup>,
    },

    #[command(about = "Say more about a command")]
    Help { topic: Vec<String> },
}

#[derive(Subcommand)]
pub enum Device {
    #[command(about = "List them, with what they are and what they run")]
    List {
        #[arg(help = "Only ones with this tag", long)]
        tag: Option<String>,
    },
    #[command(about = "Cut one off until you resume it. Also an app, phone or script")]
    Suspend { device: String },
    #[command(about = "Let a suspended one back in")]
    Resume { device: String },
    #[command(about = "Cut one off from your gateway. Also an app, phone or script")]
    Remove {
        device: String,
        #[arg(help = "Don't ask first", long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum Setup {
    #[command(about = "Make this device your gateway: the one your clients connect to")]
    Gateway {
        #[arg(help = "The one-time code from the app", long)]
        code: Option<Code>,
        #[arg(
            help = LISTEN,
            long,
            value_name = "ADDRESS"
        )]
        listen: Vec<Listen>,
        #[arg(
            help = "First leave the gateway this device belongs to, if that doesn't answer",
            long
        )]
        leave: bool,
    },
    #[command(about = "Join a gateway, so threads can run on this device too")]
    Join {
        #[arg(
            help = "The gateway's address, or the link `meh setup code` gives. Defaults to the one tried last"
        )]
        address: Option<String>,
        #[arg(help = "The one-time code from the app", long)]
        code: Option<Code>,
        #[arg(
            help = "Join as a script with this name, not as this device",
            long,
            value_name = "NAME",
            requires = "address"
        )]
        script: Option<String>,
        #[arg(
            help = "First leave the gateway this device belongs to. Its threads stay on this device",
            long,
            conflicts_with = "script"
        )]
        leave: bool,
    },
    #[command(about = "Show a code for connecting a client or another device")]
    Code,
    #[command(about = "Leave the gateway this device joined")]
    Reset {
        #[arg(help = "Don't ask first", long)]
        yes: bool,
    },
    #[command(about = "Remove meh from this device")]
    Uninstall {
        #[arg(help = "Don't ask first. Your threads stay", long)]
        yes: bool,
        #[arg(help = "Also delete every thread, worktree and sign-in here", long)]
        delete_threads: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_to_listen_is_kept_named_or_found_again() {
        let named = |all: &[&str]| {
            let all: Result<Vec<Listen>, _> = all.iter().map(|it| it.parse()).collect();
            Listen::named(&all?)
        };
        assert_eq!(named(&[]), Ok(None));
        assert_eq!(named(&["auto"]), Ok(Some(vec![])));
        let both = ["10.8.0.2", "192.168.1.24"];
        let ips = both.map(|ip| ip.parse().unwrap()).to_vec();
        assert_eq!(named(&both), Ok(Some(ips)));
        assert!(named(&["auto", "10.8.0.2"]).is_err());
        assert!(named(&["wg0"]).is_err());
    }
}
