use meh_link::{
    api::{
        Hidden, Index,
        profiles::{AgentSignInIs, EndAgentSignIn, SendAgentSignInCode},
    },
    shared::State,
};
use meh_proto::{id::ProfileId, profile::Harness};

const NOT_OPEN: &str = "This sign-in is no longer active. Start again.";

#[derive(Debug)]
pub struct AgentSignIn {
    pub profile: ProfileId,
    harness: Harness,
    run: Option<u64>,
    shown: Option<u64>,
    has_to_be_there: bool,
    is: AgentSignInIs,
    is_sending: bool,
}

impl AgentSignIn {
    pub fn new(profile: ProfileId, harness: Harness) -> Self {
        Self {
            profile,
            harness,
            run: None,
            shown: None,
            has_to_be_there: false,
            is: AgentSignInIs::Starting,
            is_sending: false,
        }
    }

    pub fn has_begun(&mut self, run: u64) {
        self.run = self.run.max(Some(run));
    }

    pub fn ends(&self) -> Option<EndAgentSignIn> {
        let (profile, run) = (self.profile, self.run?);
        (!self.is.is_over()).then_some(EndAgentSignIn { profile, run })
    }

    pub fn is_cut_off(&mut self) {
        self.has_to_be_there = self.run.is_some();
    }

    pub fn is(&self) -> &AgentSignInIs {
        match self.is_sending {
            true => &AgentSignInIs::Checking,
            false => &self.is,
        }
    }

    pub fn takes_a_code(&self) -> bool {
        matches!(self.is(), AgentSignInIs::Open { code: None, .. })
    }

    pub fn sends(&mut self, code: String) -> Option<SendAgentSignInCode> {
        if !self.takes_a_code() {
            return None;
        }
        self.is_sending = true;
        Some(SendAgentSignInCode {
            profile: self.profile,
            run: self.shown,
            code: Hidden(code),
        })
    }

    pub fn couldnt_send(&mut self) {
        self.is_sending = false;
    }

    pub fn refused_the_code(&self, state: &State) -> Option<String> {
        let site = state.ways(self.harness).site;
        let who = site.map_or_else(|| self.harness.name().to_owned(), |site| site.name);
        match self.is() {
            AgentSignInIs::Open { codes_refused, .. } if *codes_refused > 0 => {
                Some(format!("{who} rejected that code."))
            }
            _ => None,
        }
    }

    pub fn fails(&mut self, why: String) {
        (self.is, self.is_sending) = (AgentSignInIs::Failed { why }, false);
    }

    pub fn moves_on(&mut self, index: &Index) -> bool {
        let Some(run) = self.run else { return false };
        let its = index.agent_sign_ins.get(&self.profile);
        let is = match its.filter(|its| its.run >= run) {
            Some(its) => {
                self.has_to_be_there = true;
                self.shown = Some(its.run);
                its.is.clone()
            }
            None if self.has_to_be_there => AgentSignInIs::Failed {
                why: NOT_OPEN.to_owned(),
            },
            None => return false,
        };
        let is_new = is != self.is;
        if is_new {
            (self.is, self.is_sending) = (is, false);
        }
        is_new
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::profiles::AgentSignIn as Listed;
    use meh_proto::id::DeviceId;

    fn open(codes_refused: usize) -> AgentSignInIs {
        AgentSignInIs::Open {
            url: "https://claude.ai/oauth".into(),
            code: None,
            codes_refused,
        }
    }

    fn lists(index: &mut Index, profile: ProfileId, run: u64, is: AgentSignInIs) {
        let listed = Listed {
            run,
            device: DeviceId::made_at(1),
            harness: Harness::IN_MEH[0],
            terminal: None,
            is,
        };
        index.agent_sign_ins.insert(profile, listed);
    }

    #[test]
    fn what_was_left_of_the_last_try_isnt_this_one() {
        let profile = ProfileId::made_at(1);
        let mut index = Index::default();
        let failed = || AgentSignInIs::Failed { why: "no".into() };
        lists(&mut index, profile, 7, failed());
        let mut its = AgentSignIn::new(profile, Harness::IN_MEH[0]);
        assert!(!its.moves_on(&index));
        its.has_begun(8);
        assert!(!its.moves_on(&index), "its news hasn't come");
        assert_eq!(its.is(), &AgentSignInIs::Starting);
        assert_eq!(its.ends(), Some(EndAgentSignIn { profile, run: 8 }));
        its.has_begun(6);
        assert!(!its.moves_on(&index), "an answer that came late");
        lists(&mut index, profile, 8, failed());
        assert!(its.moves_on(&index));
        assert_eq!(its.is(), &failed());
        assert_eq!(its.ends(), None);
    }

    #[test]
    fn a_sent_code_is_checked_until_something_new_is_said() {
        let profile = ProfileId::made_at(1);
        let mut index = Index::default();
        let mut its = AgentSignIn::new(profile, Harness::IN_MEH[0]);
        its.has_begun(1);
        lists(&mut index, profile, 1, open(0));
        assert!(its.moves_on(&index) && its.takes_a_code());
        assert_eq!(its.refused_the_code(&index.state), None);
        let sends = its.sends("abc".to_owned()).unwrap();
        assert_eq!((sends.profile, sends.run), (profile, Some(1)));
        assert!(its.sends("abc".to_owned()).is_none(), "one at a time");
        assert!(!its.moves_on(&index));
        assert_eq!(its.is(), &AgentSignInIs::Checking);
        lists(&mut index, profile, 1, open(1));
        assert!(its.moves_on(&index) && its.takes_a_code());
        assert_eq!(
            its.refused_the_code(&index.state).unwrap(),
            "Claude rejected that code."
        );
    }

    #[test]
    fn one_that_was_there_or_missing_after_a_cut_is_over() {
        let profile = ProfileId::made_at(1);
        let empty = Index::default();
        let mut index = Index::default();
        lists(&mut index, profile, 1, open(0));
        let is_over = |its: &AgentSignIn| its.is().is_over();

        let mut its = AgentSignIn::new(profile, Harness::IN_MEH[0]);
        its.has_begun(1);
        its.moves_on(&index);
        assert!(its.moves_on(&empty) && is_over(&its));

        let mut its = AgentSignIn::new(profile, Harness::IN_MEH[0]);
        its.is_cut_off();
        its.has_begun(1);
        assert!(!its.moves_on(&empty), "it began after that");
        its.is_cut_off();
        assert!(its.moves_on(&empty) && is_over(&its));
    }
}
