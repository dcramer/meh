use super::{ClientState, Happened, Notice, Problem, What};
use crate::actions::{
    Act, Began, Doing, FOR_A_DROP, Goes, MAY_HAVE_WORKED, NotDone, Repeats, Tells,
};
use crate::live_sessions::{LiveSessions, Writers};
use meh_link::{
    api::{
        Endpoint, ErrorCode, News,
        profiles::{EndAgentSignIn, SendAgentSignInCode},
    },
    client::ClientError,
};
use std::sync::{Arc, atomic::Ordering};
use tokio::sync::mpsc::UnboundedSender;
use tracing::Instrument as _;

pub struct Which {
    name: String,
    number: u64,
}

pub type Acted = Box<dyn FnOnce(&mut ClientState) -> Vec<Notice> + Send>;

type Answered<A> = Result<<A as Act>::Answer, ClientError>;

struct Ends<A: Act>(Option<(Began<A>, Option<u64>, UnboundedSender<Happened>)>);

impl<A: Act> Ends<A> {
    fn with(&mut self, answer: Answered<A>, is_unsure: bool) {
        if let Some((began, started_space_seq, happens)) = self.0.take() {
            let ends: Acted =
                Box::new(move |board| board.acted(began, started_space_seq, answer, is_unsure));
            let _ = happens.send(Happened(What::Acted(ends)));
        }
    }
}

impl<A: Act> Drop for Ends<A> {
    fn drop(&mut self) {
        self.with(Err(ClientError::Lost), true);
    }
}

impl ClientState {
    pub fn live(&self) -> Option<LiveSessions> {
        let link = self.link.clone()?;
        Some(LiveSessions::on(link, self.writers.clone()))
    }

    pub fn does<A: Act>(&mut self, act: A) -> Doing<A> {
        if let Some(doing) = self.acts.find(&act) {
            return doing;
        }
        let tells = self.tells_of_a_problem();
        let can_begin = !self.is_away || act.begins_while_away();
        let link = self.link.clone().filter(|_| can_begin);
        let Some(link) = link else {
            let why = format!("can't reach {}", self.gateway_name());
            return Doing::never_began(self.wasnt_done(&act, why, None, false), tells);
        };
        self.acts.stops_what_it_replaces(&act);
        self.has_changed = true;
        let started_space_seq = act.space_id().map(|space| self.space_seq(space));
        let happens = self.happens.clone();
        self.acts.begins(act, tells, |began| {
            let (name, number) = (began.name.clone(), began.number);
            let opens = happens.clone();
            let goes = Goes::new(link.clone(), move |url| {
                let name = name.clone();
                let _ = opens.send(Happened(What::OpensPage(Which { name, number }, url)));
            });
            let act = began.act.clone();
            let mut ends = Ends(Some((began, started_space_seq, happens)));
            let going = async move {
                let answer = act.go(goes.clone()).await;
                ends.with(answer, goes.is_unsure());
            };
            link.starts(going.in_current_span())
        })
    }

    #[expect(clippy::disallowed_methods, reason = "nobody waits for it")]
    pub fn says<E: Endpoint>(&self, asked: E) {
        if let Some(link) = &self.link {
            drop(link.tell(asked));
        }
    }

    pub(crate) fn says_until_its_heard<E: Repeats>(&self, asked: E) {
        if let Some(link) = &self.link {
            let goes = Goes::new(link.clone(), |_| ());
            link.spawn(async move { drop(goes.tell_again(asked, FOR_A_DROP).await) });
        }
    }

    pub fn ends_agent_sign_in(&mut self, ending: EndAgentSignIn) {
        self.stops(|its: &SendAgentSignInCode| {
            its.profile == ending.profile && its.run.is_none_or(|run| run == ending.run)
        });
        self.says_until_its_heard(ending);
    }

    pub fn ends_provider_sign_in(
        &mut self,
        ending: meh_link::api::provider_keys::EndProviderSignIn,
    ) {
        self.says_until_its_heard(ending);
    }

    pub fn is_doing<A: Act>(&self, which: impl Fn(&A) -> bool) -> bool {
        self.acts.is_going(which)
    }

    pub fn doing<A: Act>(&self, which: impl Fn(&A) -> bool) -> Option<Doing<A>> {
        self.acts.one_of(which)
    }

    pub fn page_of<'a, A: Act>(&'a self, which: impl Fn(&A) -> bool + 'a) -> Option<&'a str> {
        self.acts.page_of(which)
    }

    pub fn stops<A: Act>(&mut self, which: impl Fn(&A) -> bool) {
        self.has_changed |= self.acts.stops(which);
    }

    pub(super) fn leaves_what_its_doing(&mut self) {
        self.acts.stop_all();
        self.writers = Writers::default();
        self.gateways.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn is_unheard(&self, gateway: u64, problem: Problem) -> Vec<Notice> {
        let is_its = gateway == self.gateways.load(Ordering::Acquire);
        is_its
            .then_some(Notice::Problem(problem))
            .into_iter()
            .collect()
    }

    fn tells_of_a_problem(&self) -> Tells {
        let (happens, now_at) = (self.happens.clone(), self.gateways.clone());
        let gateway = now_at.load(Ordering::Acquire);
        let to = Arc::new(move |problem| {
            let _ = happens.send(Happened(What::Unheard(gateway, Box::new(problem))));
        });
        Tells {
            gateway,
            now_at,
            to,
        }
    }

    pub(super) fn opens_page(&mut self, which: &Which, url: String) -> Vec<Notice> {
        if !self.acts.opens(&which.name, which.number, &url) {
            return vec![];
        }
        self.has_changed = true;
        vec![Notice::Opens(url)]
    }

    fn wasnt_done(
        &self,
        act: &impl Act,
        why: String,
        code: Option<ErrorCode>,
        may_have_arrived: bool,
    ) -> NotDone {
        let to = act.to(&self.index);
        let problem = match may_have_arrived {
            true => Problem::once(MAY_HAVE_WORKED, format!("meh tried to {to}, but {why}")),
            false => Problem::once(format!("Couldn't {to}"), why.clone()),
        };
        NotDone {
            problem: Box::new(problem),
            why,
            code,
            may_have_arrived,
        }
    }

    fn acted<A: Act>(
        &mut self,
        began: Began<A>,
        started_space_seq: Option<u64>,
        answer: Answered<A>,
        is_unsure: bool,
    ) -> Vec<Notice> {
        let Began {
            name,
            number,
            act,
            one,
            at,
        } = began;
        if !self.acts.ends(&name, number) {
            return vec![];
        }
        self.has_changed = true;
        let didnt = answer.as_ref().ok().and_then(|answer| act.didnt(answer));
        let outcome = match (&answer, &didnt) {
            (Ok(_), None) => "",
            (Ok(_), Some(didnt)) if didnt.may_have_worked => "unsure",
            (Err(_), _) if is_unsure => "unsure",
            (Err(error), _) if error.is_no_answer() => "away",
            (Err(_) | Ok(_), _) => "refused",
        };
        let about = [("rpc.method", A::NAME), ("error.type", outcome)];
        meh_telemetry::timed("meh.act.duration", at.elapsed(), &about);
        if let Some(thread) = act.goes_with() {
            self.queries.is_old_with(thread);
        }
        act.makes_old(&self.queries);
        if let Ok(answer) = &answer {
            act.shows(answer, &self.index, &self.queries);
        }
        let mut notices = vec![];
        match answer {
            Ok(answer) => match didnt {
                Some(it) => {
                    let not_done = self.wasnt_done(&*act, it.why, None, it.may_have_worked);
                    one.ends(Err(not_done));
                }
                None => {
                    if let Some(space) = act.space_id()
                        && started_space_seq == Some(self.space_seq(space))
                        && self.index.beneath(|index| {
                            let Some(mut summary) = act.space_update(&answer, index) else {
                                return false;
                            };
                            if let Some(existing) = index.spaces.get(&space) {
                                if summary.memory_hash.is_none() {
                                    summary.memory_hash = existing.memory_hash.clone();
                                }
                                summary.files_rev = summary.files_rev.max(existing.files_rev);
                            }
                            let summary = Some(Box::new(summary));
                            index.apply(News::Space { space, summary });
                            true
                        })
                    {
                        self.bump_space_seq(space);
                        self.show_unstarted();
                        self.keeps_index_soon();
                        notices.push(Notice::SpacesChanged);
                    }
                    if let Some(said) = act.said() {
                        self.has_said(said);
                    }
                    let problems = act.but(&answer, &self.index).into_iter();
                    notices.extend(problems.map(Notice::Problem));
                    one.ends(Ok(Arc::new(answer)));
                }
            },
            Err(error) => {
                let why = match &error {
                    ClientError::Unreachable { .. } | ClientError::Lost if is_unsure => {
                        format!("{} didn't respond", self.gateway_name())
                    }
                    error => self.why(error),
                };
                let code = match error {
                    ClientError::Refused { code, .. } => Some(code),
                    _ => None,
                };
                one.ends(Err(self.wasnt_done(&*act, why, code, is_unsure)));
            }
        }
        self.asks_for_whats_shown();
        notices
    }
}
