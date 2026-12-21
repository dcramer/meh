use crate::release::{Feed, FetchError, KEYS, ReleaseError, Version, is_signed};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_proto::profile::Harness;
use meh_telemetry::Ours;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

const CLOCKS_DIFFER_BY: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub at: u64,
    pub version: Version,
    pub newest_agents: BTreeMap<Harness, Version>,
    pub newest_commands: BTreeMap<String, Version>,
    pub reports: Ours,
    pub text: String,
}

impl Notice {
    pub fn apply_to_reports(&self) {
        meh_telemetry::follow_ours(self.reports.clone());
    }

    fn read(text: &str, keys: &str) -> Result<Self, ReleaseError> {
        let (said, signature) = text
            .trim_end()
            .rsplit_once("\nsigned ")
            .ok_or(ReleaseError::Signature)?;
        let signed = &text[..=said.len()];
        let signature = STANDARD.decode(signature).unwrap_or_default();
        let mut keys = keys.split_whitespace();
        if !keys.any(|key| is_signed(signed.as_bytes(), &signature, key)) {
            return Err(ReleaseError::Signature);
        }
        let mut lines = said.lines().filter_map(|line| line.split_once(' '));
        let at = lines
            .next()
            .filter(|(meh, _)| *meh == "meh")
            .and_then(|(_, about)| about.strip_prefix("notice ")?.parse().ok());
        let (mut version, mut newest_agents) = (None, BTreeMap::new());
        let mut newest_commands = BTreeMap::new();
        let mut reports = Ours::BuiltIn;
        for (about, says) in lines {
            match about {
                "version" => version = says.parse().ok(),
                "agent" => newest_agents.extend(read_agent(says)),
                "command" => newest_commands.extend(read_command(says)),
                "reports" if says == "none" => reports = Ours::Nowhere,
                "reports" => reports = Ours::At(says.to_owned()),
                _ => {}
            }
        }
        let is_from_now = |at: &u64| *at <= now().saturating_add(CLOCKS_DIFFER_BY);
        let at = at.filter(is_from_now);
        let (at, version) = at.zip(version).ok_or(ReleaseError::Unreadable)?;
        Ok(Self {
            at,
            version,
            newest_agents,
            newest_commands,
            reports,
            text: text.to_owned(),
        })
    }
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.unwrap_or_default().as_secs()
}

fn read_agent(says: &str) -> Option<(Harness, Version)> {
    let (agent, newest) = says.split_once(' ')?;
    let agent = serde_json::from_value(agent.into()).ok()?;
    Some((agent, newest.parse().ok()?))
}

fn read_command(says: &str) -> Option<(String, Version)> {
    let (command, newest) = says.split_once(' ')?;
    Some((command.to_owned(), newest.parse().ok()?))
}

#[derive(Clone, Debug)]
pub struct Notices {
    feed: Feed,
    keys: &'static str,
    file: PathBuf,
    taking: Arc<Mutex<()>>,
}

impl Notices {
    pub fn new(folder: &Path) -> Option<Self> {
        Some(Self::checked_with(KEYS?, folder))
    }

    pub fn checked_with(keys: &'static str, folder: &Path) -> Self {
        Self {
            feed: Feed::default(),
            keys,
            file: folder.join("notice"),
            taking: Arc::default(),
        }
    }

    pub fn kept(&self) -> Option<Notice> {
        let text = std::fs::read_to_string(&self.file).ok()?;
        Notice::read(&text, self.keys).ok()
    }

    pub async fn look(&self) -> Result<Notice, ReleaseError> {
        self.take(&self.feed.notice().await?)
    }

    pub fn take(&self, text: &str) -> Result<Notice, ReleaseError> {
        let new = Notice::read(text, self.keys)?;
        let _taking = self.taking.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(kept) = self.kept().filter(|kept| kept.at >= new.at) {
            return Ok(kept);
        }
        let beside = self.file.with_extension("new");
        std::fs::write(&beside, text)
            .and_then(|()| std::fs::rename(&beside, &self.file))
            .map_err(FetchError::from)?;
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::tests::Signer;

    fn signed(signer: &Signer, said: &str) -> String {
        let signature = STANDARD.encode(signer.sign(said.as_bytes()));
        format!("{said}signed {signature}\n")
    }

    fn notices(keys: String) -> meh_testing::Within<Notices> {
        meh_testing::Folder::new().holds(|folder| Notices::checked_with(keys.leak(), &folder))
    }

    #[test]
    fn only_a_signed_notice_is_read() {
        let (first, spare, other) = (Signer::new(), Signer::new(), Signer::new());
        let keys = format!("{} {}", first.public(), spare.public());
        let said = "meh notice 20\nversion 0.4.2\nsomething from later 7\n\
                    agent codex 0.200.3\nagent from_later 1.0.0\nagent claude_code\n\
                    command gh 2.108.0\ncommand sentry newest\n";
        let expected = |text: &str| Notice {
            text: text.to_owned(),
            at: 20,
            version: Version::new(0, 4, 2),
            newest_agents: [(Harness::Codex, Version::new(0, 200, 3))].into(),
            newest_commands: [("gh".to_owned(), Version::new(2, 108, 0))].into(),
            reports: Ours::BuiltIn,
        };
        for signer in [&first, &spare] {
            let text = signed(signer, said);
            assert_eq!(Notice::read(&text, &keys).unwrap(), expected(&text));
        }
        let right = signed(&first, said);
        for wrong in [
            signed(&other, said),
            right.replace("0.4.2", "0.4.1"),
            format!("{right}version 0.4.1\n"),
            said.to_owned(),
            String::new(),
        ] {
            let read = Notice::read(&wrong, &keys);
            assert!(matches!(read, Err(ReleaseError::Signature)), "{wrong}");
        }
    }

    #[test]
    fn reports_go_where_the_notice_says() {
        let signer = Signer::new();
        let reports = |line: &str| {
            let said = format!("meh notice 20\nversion 0.4.2\n{line}");
            let read = Notice::read(&signed(&signer, &said), &signer.public());
            read.unwrap().reports
        };
        assert_eq!(reports(""), Ours::BuiltIn);
        assert_eq!(reports("reports none\n"), Ours::Nowhere);
        let there = "https://a@one.example.com/1";
        assert_eq!(
            reports(&format!("reports {there}\n")),
            Ours::At(there.into())
        );
    }

    #[test]
    fn nothing_else_we_sign_passes_for_a_notice() {
        let signer = Signer::new();
        for said in [
            "mehd 0.4.2\nabc123  mehd-linux-x64\n",
            "meh notice soon\nversion 0.4.2\n",
            "meh notice 20\nversion newest\n",
            "meh notice 20\n",
        ] {
            let read = Notice::read(&signed(&signer, said), &signer.public());
            assert!(matches!(read, Err(ReleaseError::Unreadable)), "{said}");
        }
    }

    #[test]
    fn the_newest_notice_is_kept_whatever_comes_after() {
        let signer = Signer::new();
        let notices = notices(signer.public());
        assert_eq!(notices.kept(), None);
        let says = |at, version| signed(&signer, &format!("meh notice {at}\nversion {version}\n"));
        let version = |text: &str| notices.take(text).unwrap().version.to_string();

        assert_eq!(version(&says(20, "0.4.2")), "0.4.2");
        assert_eq!(version(&says(10, "0.4.9")), "0.4.2", "an old one came back");
        assert_eq!(version(&says(30, "0.4.1")), "0.4.1", "0.4.2 was withdrawn");
        assert!(notices.take("meh notice 40\nversion 9.9.9\n").is_err());
        assert_eq!(notices.kept().unwrap().at, 30);
    }

    #[test]
    fn a_notice_from_far_ahead_doesnt_stop_the_ones_after_it() {
        let (stolen, spare) = (Signer::new(), Signer::new());
        let notices = notices(format!("{} {}", stolen.public(), spare.public()));
        let says = |signer, at| signed(signer, &format!("meh notice {at}\nversion 0.4.2\n"));
        for at in [u64::MAX, now() + CLOCKS_DIFFER_BY + 600] {
            let ahead = says(&stolen, at);
            assert!(matches!(
                notices.take(&ahead),
                Err(ReleaseError::Unreadable)
            ));
            std::fs::write(&notices.file, ahead).unwrap();
            assert_eq!(notices.kept(), None);
            notices.take(&says(&spare, now())).unwrap();
            assert!(notices.kept().is_some());
        }
        notices.take(&says(&spare, now() + 600)).unwrap();
    }
}
