use super::{
    OnPath,
    cards::{Card, Cards},
    known,
};
use crate::timed_command::answer_within;
use meh_link::hardware::whole_gb;
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const PROGRAM: &str = "nvidia-smi";
const WINDOWS_OWN: &str = "usr/lib/wsl/lib/nvidia-smi";
const ASKS: [&str; 2] = [
    "--query-gpu=pci.bus_id,name,memory.total",
    "--format=csv,noheader,nounits",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nvidia {
    Lists(Vec<Listed>),
    Fails,
    CantSay,
    HasntAnswered,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub at: Option<String>,
    pub name: Option<String>,
    pub memory_gb: Option<u32>,
}

impl Nvidia {
    pub fn listed(&self) -> &[Listed] {
        match self {
            Self::Lists(all) => all,
            Self::Fails | Self::CantSay | Self::HasntAnswered => &[],
        }
    }

    pub fn lists(&self, card: &Card) -> Option<&Listed> {
        let mut all = self.listed().iter();
        all.find(|listed| listed.at.as_ref() == Some(&card.at))
    }

    pub fn is_known(&self) -> bool {
        matches!(self, Self::Lists(_) | Self::Fails)
    }
}

pub fn program(root: &Path, on_path: &OnPath) -> Option<PathBuf> {
    let windows_own = root.join(WINDOWS_OWN);
    match windows_own.exists() {
        true => Some(windows_own),
        false => on_path(PROGRAM),
    }
}

pub struct Asks {
    pub program: PathBuf,
    pub cards: Cards,
}

pub struct Heard {
    pub cards: Cards,
    pub nvidia: Nvidia,
}

impl Heard {
    pub fn has_every_card(&self) -> bool {
        let mut its = self.cards.on_pci.iter();
        matches!(self.nvidia, Nvidia::Lists(_))
            && its.all(|card| !card.has_nvidias_driver() || self.nvidia.lists(card).is_some())
    }
}

impl Asks {
    pub async fn answer(self) -> Heard {
        let mut asks = Command::new(self.program);
        asks.args(ASKS);
        let nvidia = match answer_within(ANSWERS_WITHIN, asks).await {
            Some(Ok(output)) if output.status.success() => {
                Nvidia::Lists(read(&String::from_utf8_lossy(&output.stdout)))
            }
            Some(Ok(output)) if output.status.code().is_some() => Nvidia::Fails,
            Some(_) | None => Nvidia::CantSay,
        };
        Heard {
            cards: self.cards,
            nvidia,
        }
    }
}

pub fn read(said: &str) -> Vec<Listed> {
    said.lines().filter_map(one).collect()
}

fn one(line: &str) -> Option<Listed> {
    let (at, rest) = line.split_once(',')?;
    let (name, memory) = rest.rsplit_once(',')?;
    let mib = memory.trim().parse::<u64>().ok();
    Some(Listed {
        at: address(at.trim()),
        name: known(name).filter(|name| !name.starts_with('[') || !name.ends_with(']')),
        memory_gb: mib.map(|mib| whole_gb(mib.saturating_mul(1 << 20))),
    })
}

fn address(said: &str) -> Option<String> {
    let (domain, on_it) = said.split_once(':')?;
    let domain = u32::from_str_radix(domain, 16).ok()?;
    Some(format!("{domain:04x}:{}", on_it.to_lowercase()))
}
