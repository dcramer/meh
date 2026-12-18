use super::manual;
use clap::{Args, Parser, Subcommand};
use meh_link::{pairing::Code, release::VERSION};
use std::net::IpAddr;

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
        help = "Listen on this address instead of the local network and Tailscale",
        long,
        requires = "gateway"
    )]
    pub listen: Vec<IpAddr>,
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
    #[command(about = "Update meh now, if there's anything newer")]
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
        #[arg(help = "Don't ask first, even if threads are running there", long)]
        yes: bool,
        #[arg(help = "Install this mehd there, once nothing's running. Only works on a device whose mehd you built", long, value_name = "FILE", conflicts_with_all = ["all", "check", "yes"])]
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
            help = "Listen on this address instead of the local network and Tailscale",
            long
        )]
        listen: Vec<IpAddr>,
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
