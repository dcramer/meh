use super::completions;
use clap::{Args, Parser, Subcommand};
use clap_complete::engine::ArgValueCompleter;
use meh_link::pairing::Code;
use std::{net::IpAddr, path::PathBuf};

#[derive(Parser)]
#[command(
    about = "meh runs coding agents, each in its own git worktree",
    name = "meh",
    version,
    disable_help_subcommand = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[arg(help = "Answer in JSON", long, global = true)]
    pub json: bool,
    #[command(flatten)]
    pub run: Run,
}

#[derive(Args, Default)]
pub struct Run {
    #[arg(help = "Run as a gateway", long, hide = true)]
    pub gateway: bool,
    #[arg(
        help = "Join a gateway, then run",
        long,
        value_name = "ADDRESS",
        hide = true,
        conflicts_with = "gateway"
    )]
    pub join: Option<String>,
    #[arg(help = "The one-time code from the app", long, hide = true)]
    pub code: Option<Code>,
    #[arg(
        help = "Listen on this address instead of the local network and Tailscale",
        long,
        hide = true,
        requires = "gateway"
    )]
    pub listen: Vec<IpAddr>,
}

impl Run {
    pub fn is_given(&self) -> bool {
        self.gateway || self.join.is_some() || self.code.is_some() || !self.listen.is_empty()
    }
}

#[derive(Subcommand)]
pub enum Command {
    #[command(about = "List threads, and start, follow, read, answer or stop one")]
    Thread {
        #[command(subcommand)]
        what: Option<Thread>,
    },
    #[command(about = "List your projects, and where they are")]
    Project {
        #[command(subcommand)]
        what: Option<List>,
    },
    #[command(about = "List your profiles: an agent and an account each")]
    Profile {
        #[command(subcommand)]
        what: Option<List>,
    },
    #[command(about = "List your connectors, and the projects that use them")]
    Connector {
        #[command(subcommand)]
        what: Option<Connector>,
    },
    #[command(about = "List your computers, and rename, tag or remove one")]
    Computer {
        #[command(subcommand)]
        what: Option<Computer>,
    },

    #[command(about = "Say how mehd is doing on this computer")]
    Status,
    #[command(about = "Check that everything works, and say what to do if it doesn't")]
    Doctor {
        #[arg(help = "Another computer of yours. Defaults to this one", add = ArgValueCompleter::new(completions::computers))]
        computer: Option<String>,
        #[arg(help = "Print a report to share, without secrets in it", long)]
        report: bool,
    },
    #[command(about = "Show what mehd wrote down on this computer")]
    Logs {
        #[arg(help = "Go on with what it writes from now on", long, short)]
        follow: bool,
        #[arg(help = "How many lines", long, short = 'n', default_value_t = 50)]
        lines: usize,
    },
    #[command(about = "Start a newer version of meh now, if there is one")]
    Update {
        #[arg(help = "Another computer of yours. Defaults to this one", add = ArgValueCompleter::new(completions::computers), conflicts_with = "all")]
        computer: Option<String>,
        #[arg(help = "Every computer that has one waiting", long)]
        all: bool,
        #[arg(help = "Only say whether there is one", long)]
        check: bool,
        #[arg(help = "Don't ask first, even if threads are running there", long)]
        yes: bool,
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

    #[command(about = "Set this computer up, or take meh off it")]
    Setup {
        #[command(subcommand)]
        what: Option<Setup>,
    },

    #[command(about = "Print what makes a shell complete `meh` commands")]
    Completions { shell: String },
    #[command(about = "Say more about a command, or about how to do something")]
    Help {
        #[arg(
            help = "A command, or one of: subthreads, waiting, pull-requests, computers, replies"
        )]
        topic: Vec<String>,
    },

    #[command(
        about = "Serve meh's tools to an agent over MCP, or pass on one of the project's servers",
        hide = true
    )]
    Mcp { server: Option<String> },
    #[command(about = "Runs around each of an agent's tool calls", hide = true)]
    Hook,
    #[command(
        about = "Prints the ChatGPT token lent to this computer, for Codex. It asks again whenever one is refused, so a thread outlives its token",
        hide = true
    )]
    Token { socket: PathBuf, name: String },
}

#[derive(Subcommand)]
pub enum List {
    #[command(about = "List them")]
    List,
}

#[derive(Subcommand)]
pub enum Connector {
    #[command(about = "List them")]
    List,
    #[command(about = "Connectors are added in the app", hide = true)]
    Add {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<String>,
    },
    #[command(about = "And removed there", hide = true)]
    Remove {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum Thread {
    #[command(about = "List open threads, the ones that need you first")]
    List {
        #[arg(help = "Only this project's", long, add = ArgValueCompleter::new(completions::projects))]
        project: Option<String>,
        #[arg(help = "Archived ones too", long)]
        archived: bool,
    },
    #[command(about = "Start an agent on something, in a worktree of its own")]
    Start(StartThread),
    #[command(about = "Show what a thread does as it happens")]
    Follow {
        #[arg(add = ArgValueCompleter::new(completions::threads))]
        thread: String,
        #[arg(help = "Stop once it's finished, or needs you", long)]
        until_done: bool,
        #[arg(
            help = "How long at most, such as 30m or 2h. Ends with exit code 5 if it isn't done",
            long
        )]
        deadline: Option<String>,
    },
    #[command(about = "Read a thread's state, latest messages and changed files")]
    Read {
        #[arg(add = ArgValueCompleter::new(completions::threads))]
        thread: String,
        #[arg(help = "How many messages", long, default_value_t = 3)]
        limit: usize,
    },
    #[command(about = "Send a thread a message")]
    Send {
        #[arg(add = ArgValueCompleter::new(completions::threads))]
        thread: String,
        #[arg(help = "What to say. Or - for standard input")]
        message: String,
    },
    #[command(about = "Answer what a thread asked, or see the question")]
    Answer {
        #[arg(add = ArgValueCompleter::new(completions::threads))]
        thread: String,
        #[arg(
            help = "The number of a choice, or your own words. Leave it out to see the question"
        )]
        answer: Option<String>,
    },
    #[command(about = "Interrupt a thread")]
    Stop {
        #[arg(add = ArgValueCompleter::new(completions::threads))]
        thread: String,
    },
    #[command(about = "Put a thread away. A message brings it back")]
    Archive {
        #[arg(add = ArgValueCompleter::new(completions::threads))]
        thread: String,
        #[arg(help = "Don't ask first, even if it's running", long)]
        yes: bool,
    },
}

#[derive(Args)]
pub struct StartThread {
    #[arg(help = "What to do. Or - for standard input")]
    pub prompt: String,
    #[arg(help = "Defaults to the one this folder belongs to", long, add = ArgValueCompleter::new(completions::projects))]
    pub project: Option<String>,
    #[arg(help = "A few words. Defaults to the first ones of the prompt", long)]
    pub title: Option<String>,
    #[arg(help = "Defaults to the project's", long, add = ArgValueCompleter::new(completions::profiles))]
    pub profile: Option<String>,
    #[arg(help = "Defaults to the profile's", long)]
    pub model: Option<String>,
    #[arg(help = "Defaults to the profile's", long)]
    pub effort: Option<String>,
    #[arg(help = "A computer, a tag such as gpu, or anywhere", long, add = ArgValueCompleter::new(completions::computers))]
    pub on: Option<String>,
}

#[derive(Subcommand)]
pub enum Computer {
    #[command(about = "List them, with what they are and what they run")]
    List {
        #[arg(help = "Only ones with this tag", long)]
        tag: Option<String>,
    },
    #[command(about = "Call one something else")]
    Rename {
        #[arg(add = ArgValueCompleter::new(completions::computers))]
        computer: String,
        name: String,
    },
    #[command(about = "Give one a tag, so threads can ask for it")]
    Tag {
        #[arg(add = ArgValueCompleter::new(completions::computers))]
        computer: String,
        tag: String,
        #[arg(help = "Take the tag off again", long)]
        remove: bool,
    },
    #[command(about = "Cut one off from your gateway. Its threads stay on it")]
    Remove {
        #[arg(add = ArgValueCompleter::new(completions::computers))]
        computer: String,
        #[arg(help = "Don't ask first", long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum Setup {
    #[command(about = "Make this computer your gateway: the one your apps connect to")]
    Gateway {
        #[arg(help = "The one-time code from the app", long)]
        code: Option<Code>,
        #[arg(
            help = "Listen on this address instead of the local network and Tailscale",
            long
        )]
        listen: Vec<IpAddr>,
    },
    #[command(about = "Join a gateway, so threads can run on this computer too")]
    Join {
        #[arg(
            help = "The gateway's address, or the link `meh setup code` gives. Defaults to the one tried last"
        )]
        address: Option<String>,
        #[arg(help = "The one-time code from the app", long)]
        code: Option<Code>,
        #[arg(
            help = "Join as a script with this name, not as this computer",
            long,
            value_name = "NAME",
            requires = "address"
        )]
        script: Option<String>,
    },
    #[command(about = "Show a code for connecting an app, another computer or a script")]
    Code,
    #[command(about = "Leave the gateway this computer joined")]
    Reset {
        #[arg(help = "Don't ask first", long)]
        yes: bool,
    },
    #[command(about = "Remove meh from this computer")]
    Uninstall {
        #[arg(help = "Don't ask first. Your threads stay", long)]
        yes: bool,
        #[arg(help = "Also delete every thread, worktree and sign-in here", long)]
        delete_threads: bool,
    },
}
