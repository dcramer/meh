use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct Interrupt {
    keeps_what_runs: bool,
    is_asked: bool,
    read_since: Vec<String>,
}

impl Interrupt {
    pub fn new(keeps_what_runs: bool) -> Self {
        Self {
            keeps_what_runs,
            ..Self::default()
        }
    }

    pub fn keeps_what_runs(&self) -> bool {
        self.keeps_what_runs
    }

    pub fn asks(&mut self) {
        self.is_asked = true;
    }

    pub fn is_asked(&self) -> bool {
        self.is_asked
    }

    pub fn may_cut_off(&mut self, handover: &str) {
        self.read_since.push(handover.to_owned());
    }

    pub fn may_have_cut_off(&self, handover: &String) -> bool {
        self.read_since.contains(handover)
    }

    pub fn takes_read_since(&mut self) -> Vec<String> {
        std::mem::take(&mut self.read_since)
    }
}
