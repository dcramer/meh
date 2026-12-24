use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(super) const LONGEST_LACK: usize = 80;
const MOST_READS: usize = 16;
const LONGEST_SETUP: usize = 2000;
const LONGEST_COMMAND: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Works {
    Ready {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        but: Option<Lack>,
    },
    Missing {
        what: String,
        #[serde(default, flatten)]
        fix: Fix,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lack {
    pub what: String,
    #[serde(default, flatten)]
    pub fix: Fix,
}

impl Works {
    pub const READY: Self = Self::Ready { but: None };

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    pub fn locked(&self) -> Option<&Path> {
        match self {
            Self::Missing { fix, .. } => fix.locked.as_deref(),
            Self::Ready { but } => but.as_ref()?.fix.locked.as_deref(),
            Self::Unknown => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Fix {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<PathBuf>,
}

impl Fix {
    pub fn for_an_agent(&self) -> Option<String> {
        let runs = self.command.as_ref().map(|command| {
            format!("The person has to run this there, since it needs a password: `{command}`")
        });
        let all: Vec<_> = self.setup.iter().cloned().chain(runs).collect();
        (!all.is_empty()).then(|| all.join("\n"))
    }

    fn checked(self) -> Result<Self, String> {
        let Self {
            setup,
            command,
            locked,
        } = self;
        if locked.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err("what it says is locked isn't a full path".to_owned());
        }
        let command = command.map(|it| it.trim().to_owned());
        let command = command.filter(|it| !it.is_empty());
        let is_plain = |it: &String| {
            it.chars().count() <= LONGEST_COMMAND && !it.chars().any(char::is_control)
        };
        if command.as_ref().is_some_and(|it| !is_plain(it)) {
            return Err("the command it says to run isn't one plain line".to_owned());
        }
        let setup = setup.map(|it| short(&it, LONGEST_SETUP));
        Ok(Self {
            setup: setup.filter(|it| !it.is_empty()),
            command,
            locked,
        })
    }
}

pub(super) fn short(words: &str, most: usize) -> String {
    words.trim().chars().take(most).collect()
}

#[derive(Clone, Debug, Deserialize)]
pub struct Answer {
    #[serde(default)]
    ready: bool,
    #[serde(default)]
    missing: Option<String>,
    #[serde(default)]
    but: Option<String>,
    #[serde(default)]
    reads: Vec<PathBuf>,
    #[serde(flatten)]
    fix: Fix,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub works: Works,
    pub reads: Vec<PathBuf>,
}

impl Checked {
    pub fn said(printed: &str) -> Result<Self, String> {
        let last = printed.trim_end().lines().next_back().unwrap_or_default();
        let mut answer: Answer =
            serde_json::from_str(last).map_err(|_| "it didn't say if it works here".to_owned())?;
        let reads = std::mem::take(&mut answer.reads);
        if reads.len() > MOST_READS || !reads.iter().all(|path| path.is_absolute()) {
            return Err(format!(
                "what it reads isn't at most {MOST_READS} full paths"
            ));
        }
        let works = answer.works()?;
        Ok(Self { works, reads })
    }
}

impl Answer {
    pub fn works(self) -> Result<Works, String> {
        let missing = self.missing.map(|what| short(&what, LONGEST_LACK));
        match (self.ready, missing) {
            (true, None) => {
                let but = self.but.map(|what| short(&what, LONGEST_LACK));
                let but = but.filter(|what| !what.is_empty());
                let but = but.map(|what| {
                    let fix = self.fix.checked()?;
                    Ok::<_, String>(Lack { what, fix })
                });
                Ok(Works::Ready {
                    but: but.transpose()?,
                })
            }
            (false, Some(what)) if !what.is_empty() => Ok(Works::Missing {
                what,
                fix: self.fix.checked()?,
            }),
            _ => Err("it didn't say if it works here".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_check_answers_with_its_last_line() {
        let ready = |said: &str| Checked::said(said).map(|it| it.works);
        assert_eq!(ready("Looking\n{\"ready\": true}\n"), Ok(Works::READY));
        let slow = json!({"ready": true, "but": "Slow", "locked": "/dev/kvm"});
        let locked = Fix {
            locked: Some("/dev/kvm".into()),
            ..Fix::default()
        };
        let but = Some(Lack {
            what: "Slow".to_owned(),
            fix: locked,
        });
        assert_eq!(ready(&slow.to_string()), Ok(Works::Ready { but }));
        let lacks = json!({"missing": "an iOS runtime", "setup": "Open Xcode", "command": " "});
        let missing = |fix| Works::Missing {
            what: "an iOS runtime".to_owned(),
            fix,
        };
        let by_an_agent = Fix {
            setup: Some("Open Xcode".to_owned()),
            ..Fix::default()
        };
        assert_eq!(ready(&lacks.to_string()), Ok(missing(by_an_agent)));
        for bad in [
            "",
            "ready",
            "{}",
            r#"{"ready": false}"#,
            r#"{"missing": " "}"#,
            r#"{"missing": "KVM", "locked": "kvm"}"#,
        ] {
            assert!(ready(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_older_meh_and_a_newer_one_agree_on_whats_ready() {
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Older {
            Ready,
        }
        let but = Some(Lack {
            what: "Slow".to_owned(),
            fix: Fix::default(),
        });
        let said = serde_json::to_string(&Works::Ready { but }).unwrap();
        assert_eq!(said, r#"{"type":"ready","but":{"what":"Slow"}}"#);
        assert_eq!(serde_json::from_str::<Older>(&said).unwrap(), Older::Ready);
        let before = serde_json::from_str::<Works>(r#"{"type":"ready"}"#);
        assert_eq!(before.unwrap(), Works::READY);
    }

    #[test]
    fn a_check_can_say_what_it_reads_in_a_sandbox() {
        let reads = |paths: &[&str]| {
            let said = json!({"ready": true, "reads": paths}).to_string();
            Checked::said(&said).map(|it| it.reads)
        };
        assert_eq!(reads(&["/opt/tool"]), Ok(vec!["/opt/tool".into()]));
        assert_eq!(reads(&[]), Ok(vec![]));
        assert!(reads(&["tool"]).is_err());
        assert!(reads(&["/opt/tool"; MOST_READS + 1]).is_err());
    }

    #[test]
    fn a_command_is_one_plain_line_that_the_person_runs() {
        let says = |command: &str| {
            let said = json!({"missing": "KVM", "command": command, "setup": "Run it"});
            match Checked::said(&said.to_string()).map(|it| it.works) {
                Ok(Works::Missing { fix, .. }) => Ok(fix.for_an_agent().unwrap()),
                other => Err(format!("{other:?}")),
            }
        };
        let command = "sudo usermod -aG kvm $USER";
        let how = "Run it\nThe person has to run this there, since it needs a password: \
                   `sudo usermod -aG kvm $USER`";
        assert_eq!(says(command).as_deref(), Ok(how));
        assert_eq!(says(" ").as_deref(), Ok("Run it"));
        for bad in ["one\ntwo", "one\u{1b}[2K", &"x".repeat(201)] {
            assert!(says(bad).is_err(), "{bad}");
        }
    }
}
