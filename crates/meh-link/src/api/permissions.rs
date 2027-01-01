use super::{
    Scope,
    automations::{AutomationApprovalEdit, AutomationQuestion},
    connector_skills::{SkillFile, SkillToReview},
    endpoint::endpoint,
};
use crate::shared::ToolOwner;
use meh_proto::{
    event::PermissionEnd,
    id::{ArtifactId, PermissionId, ThreadId},
    thread::AsksPermission,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const FORMAT: u32 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AwaitedAuth {
    #[default]
    SignIn,
    Key,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AwaitedSignIn {
    pub whose: ToolOwner,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<PermissionId>,
    #[serde(default)]
    pub needs: AwaitedAuth,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionState {
    Waiting,
    Approved,
    Done,
    Declined,
    Over,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRequest {
    pub thread: ThreadId,
    pub state: PermissionState,
    pub scopes: BTreeSet<String>,
    pub format: u32,
    pub title: String,
    #[serde(default)]
    pub says: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
    #[serde(default)]
    pub where_to_answer: String,
    #[serde(default)]
    pub asked_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_artifact: Option<ArtifactId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenPermission {
    pub id: PermissionId,
    pub state: PermissionState,
    pub asked_ms: u64,
}

impl OpenPermission {
    pub fn is_waiting(self) -> bool {
        self.state == PermissionState::Waiting
    }

    pub fn asks(self) -> Option<AsksPermission> {
        match self.state {
            PermissionState::Waiting => Some(AsksPermission::Waiting {
                since_ms: self.asked_ms,
            }),
            PermissionState::Approved
            | PermissionState::Done
            | PermissionState::Declined
            | PermissionState::Over => Some(AsksPermission::Answered),
            PermissionState::Unknown => None,
        }
    }

    pub fn was_allowed(self) -> bool {
        matches!(
            self.state,
            PermissionState::Approved | PermissionState::Done
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MayApprove {
    Yes,
    NeedsANewerApp,
    Elsewhere,
    NotNow,
}

impl PermissionRequest {
    pub fn may_approve(&self, has: impl Fn(Scope) -> bool) -> MayApprove {
        let named = |name: &String| Scope::ALL.iter().find(|its| its.name() == name);
        let has_it = |name: &String| named(name).is_some_and(|its| has(*its));
        if self.state != PermissionState::Waiting {
            MayApprove::NotNow
        } else if self.scopes.is_empty() || !self.scopes.iter().all(has_it) {
            MayApprove::Elsewhere
        } else if self.format > FORMAT {
            MayApprove::NeedsANewerApp
        } else {
            MayApprove::Yes
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionOutcome {
    pub end: PermissionEnd,
    pub note: String,
    pub for_the_agent: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub renews_agent: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutcomeReceipt {
    pub is_noted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission: Option<PermissionId>,
    pub note: String,
    pub for_the_agent: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<PermissionOutcome>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetPermission {
    pub permission: PermissionId,
}

endpoint!(GetPermission: GET "/v2/permissions/{permission}" (permission), Read => PermissionQuestion);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionQuestion {
    pub question: Question,
    pub hash: String,
    pub format: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovePermission {
    pub permission: PermissionId,
    pub hash: String,
    #[serde(default)]
    pub format: u32,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub leaves_out: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<Box<AutomationApprovalEdit>>,
}

endpoint!(
    ApprovePermission: POST "/v2/permissions/{permission}/approve" (permission), Operate
        => ApprovalAnswer
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApprovalAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<ChangedPermission>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedPermission {
    pub why: String,
    pub now: PermissionQuestion,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclinePermission {
    pub permission: PermissionId,
}

endpoint!(DeclinePermission: POST "/v2/permissions/{permission}/decline" (permission), Operate => ());

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadRequestedSkill {
    pub permission: PermissionId,
    pub id: String,
    pub sum: String,
}

endpoint!(
    ReadRequestedSkill: GET "/v2/permissions/{permission}/skill" (permission), Operate
        => SkillToReview
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadRequestedSkillFile {
    pub permission: PermissionId,
    pub id: String,
    pub sum: String,
    pub path: String,
}

endpoint!(
    ReadRequestedSkillFile: GET "/v2/permissions/{permission}/skill/file" (permission), Operate
        => SkillFile
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionTone {
    Plain,
    Caution,
    Danger,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Question {
    pub title: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caution: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<QuestionTone>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge_icon: Option<String>,
    pub is_experimental: bool,
    pub button: String,
    pub adds_an_agent: bool,
    pub extensions: Vec<Asked>,
    pub source: Option<Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asker: Option<Asker>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<RequestedSkill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automation: Option<Box<AutomationQuestion>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestedSkill {
    pub id: String,
    pub name: String,
    pub about: String,
    pub sum: String,
    pub contents: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asker {
    pub agent: String,
    pub thread_title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asked {
    pub name: String,
    pub brings: Vec<Line>,
    pub may: Vec<Line>,
    pub runs: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub icon: String,
    pub words: String,
    pub more: Option<String>,
    pub is_new: bool,
    pub is_program: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_mono: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub repository: String,
    pub detail: String,
    pub words: String,
    pub url: String,
}

pub const ICONS: [&str; 22] = [
    "app-window",
    "bot",
    "code-xml",
    "database",
    "diff",
    "file-text",
    "globe",
    "key",
    "layout-dashboard",
    "link",
    "log-in",
    "message-square",
    "network",
    "panel-right",
    "pencil",
    "plug",
    "refresh-cw",
    "send",
    "square-terminal",
    "terminal",
    "trash",
    "wrench",
];

impl Question {
    pub fn format(&self) -> u32 {
        let Self {
            title: _,
            text: _,
            caution,
            tone,
            badge_icon,
            is_experimental: _,
            button: _,
            adds_an_agent: _,
            extensions,
            source,
            asker,
            skills,
            automation,
        } = self;
        let caution = caution.iter().map(|_| 4);
        let tone = tone.iter().map(|_| 4);
        let badge_icon = badge_icon.iter().map(|_| 4);
        let extensions = extensions.iter().map(Asked::format);
        let source = source.iter().map(Source::format);
        let asker = asker.iter().map(Asker::format);
        let skills = skills.iter().map(RequestedSkill::format);
        let automation = automation
            .iter()
            .map(|its| if its.schedule.is_event() { 5 } else { 3 });
        let parts = caution
            .chain(tone)
            .chain(badge_icon)
            .chain(extensions)
            .chain(source)
            .chain(asker)
            .chain(skills)
            .chain(automation);
        parts.fold(1, u32::max)
    }
}

impl RequestedSkill {
    fn format(&self) -> u32 {
        let Self {
            id: _,
            name: _,
            about: _,
            sum: _,
            contents: _,
        } = self;
        2
    }
}

impl Asker {
    fn format(&self) -> u32 {
        let Self {
            agent: _,
            thread_title: _,
        } = self;
        1
    }
}

impl Asked {
    fn format(&self) -> u32 {
        let Self {
            name: _,
            brings,
            may,
            runs: _,
        } = self;
        brings.iter().chain(may).map(Line::format).fold(1, u32::max)
    }
}

impl Line {
    fn format(&self) -> u32 {
        let Self {
            icon: _,
            words: _,
            more: _,
            is_new: _,
            is_program: _,
            is_mono: _,
        } = self;
        1
    }
}

impl Source {
    fn format(&self) -> u32 {
        let Self {
            repository: _,
            detail: _,
            words: _,
            url: _,
        } = self;
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Index, News};
    use serde_json::json;

    #[test]
    fn a_question_without_an_asker_looks_as_it_did_and_a_newer_one_can_be_read() {
        let question = Question {
            title: "Add Toy?".to_owned(),
            button: "Add".to_owned(),
            ..Question::default()
        };
        let mut wire = json!({"title": "Add Toy?", "text": "", "is_experimental": false,
            "button": "Add", "adds_an_agent": false, "extensions": [], "source": null});
        assert_eq!(serde_json::to_value(&question).unwrap(), wire);
        assert_eq!(question.format(), 1);
        wire["asker"] = json!({"agent": "Claude", "thread_title": "Fix it", "mood": "bored"});
        wire["script"] = json!("rm");
        let asker = Asker {
            agent: "Claude".to_owned(),
            thread_title: "Fix it".to_owned(),
        };
        let read: Question = serde_json::from_value(wire).unwrap();
        assert_eq!(read.asker, Some(asker));
    }

    fn request() -> serde_json::Value {
        json!({"thread": ThreadId::made_at(1), "state": "waiting", "scopes": ["admin"],
            "format": 1, "title": "Add Toy"})
    }

    #[test]
    fn a_request_is_read_from_a_newer_gateway_and_one_it_cant_read_is_left_out() {
        let [newer, broken] = [1, 2].map(PermissionId::made_at);
        let mut its = request();
        its["state"] = json!("finishing");
        its["mood"] = json!("bored");
        let mut index = serde_json::to_value(Index::default()).unwrap();
        assert!(index.get("permissions").is_none(), "older apps get none");
        index["permissions"] = json!({newer.to_string(): its, broken.to_string(): {"title": "a"}});
        let index: Index =
            meh_proto::compat_serde::lenient(|| serde_json::from_value(index)).unwrap();
        assert_eq!(index.permissions.keys().collect::<Vec<_>>(), [&newer]);
        let its = &index.permissions[&newer];
        assert_eq!(its.state, PermissionState::Unknown);
        assert_eq!(its.may_approve(|_| true), MayApprove::NotNow);
    }

    #[test]
    fn news_changes_one_request_and_takes_it_away() {
        let permission = PermissionId::made_at(1);
        let news = |request: Option<serde_json::Value>| {
            let news = json!({"news": "permission", "permission": permission, "request": request});
            serde_json::from_value::<News>(news).unwrap()
        };
        let mut index = Index::default();
        index.apply(news(Some(request())));
        assert_eq!(index.permissions[&permission].title, "Add Toy");
        index.apply(news(None));
        assert!(index.permissions.is_empty());
    }

    #[test]
    fn only_an_app_that_has_every_scope_and_shows_everything_may_say_yes() {
        let read = |change: serde_json::Value| -> PermissionRequest {
            let mut its = request();
            let change = change.as_object().unwrap().clone();
            its.as_object_mut().unwrap().extend(change);
            serde_json::from_value(its).unwrap()
        };
        let all = |_| true;
        assert_eq!(read(json!({})).may_approve(all), MayApprove::Yes);
        let has_no_admin = |scope| scope != Scope::Admin;
        for (change, says) in [
            (
                json!({"scopes": ["manage", "admin"]}),
                MayApprove::Elsewhere,
            ),
            (json!({"format": FORMAT + 1}), MayApprove::Elsewhere),
        ] {
            assert_eq!(read(change).may_approve(has_no_admin), says);
        }
        for (change, says) in [
            (json!({"scopes": []}), MayApprove::Elsewhere),
            (json!({"scopes": ["admin", "moon"]}), MayApprove::Elsewhere),
            (json!({"format": FORMAT + 1}), MayApprove::NeedsANewerApp),
            (json!({"state": "approved"}), MayApprove::NotNow),
        ] {
            assert_eq!(read(change).may_approve(all), says);
        }
    }

    #[test]
    fn a_yes_without_a_format_is_read_as_one_that_shows_nothing() {
        let yes = json!({"permission": PermissionId::made_at(1), "hash": "0f"});
        let yes: ApprovePermission = serde_json::from_value(yes).unwrap();
        assert_eq!(yes.format, 0);
        assert!(yes.leaves_out.is_empty());
        assert!(yes.format < Question::default().format());
    }

    #[test]
    fn a_yes_to_everything_looks_as_it_did_and_another_names_what_it_leaves_out() {
        let permission = PermissionId::made_at(1);
        let mut yes = ApprovePermission {
            permission,
            hash: "0f".to_owned(),
            format: 1,
            leaves_out: BTreeSet::new(),
            automation: None,
        };
        let mut wire = json!({"permission": permission, "hash": "0f", "format": 1});
        assert_eq!(serde_json::to_value(&yes).unwrap(), wire);
        yes.leaves_out.insert("release-notes".to_owned());
        wire["leaves_out"] = json!(["release-notes"]);
        assert_eq!(serde_json::to_value(&yes).unwrap(), wire);
        let read: ApprovePermission = serde_json::from_value(wire).unwrap();
        assert_eq!(read, yes);
    }

    #[test]
    fn a_question_with_skills_needs_the_second_format() {
        let question = Question {
            skills: vec![RequestedSkill::default()],
            ..Question::default()
        };
        assert_eq!(question.format(), 2);
        let wire = serde_json::to_value(&question).unwrap();
        assert_eq!(serde_json::from_value::<Question>(wire).unwrap(), question);
        let mut its = request();
        its["format"] = json!(question.format());
        let its: PermissionRequest = serde_json::from_value(its).unwrap();
        assert_eq!(its.may_approve(|_| true), MayApprove::Yes);

        let cautioned = Question {
            caution: Some("Unverified server.".to_owned()),
            ..Question::default()
        };
        assert_eq!(cautioned.format(), 4);
        assert_eq!(Question::default().format(), 1);
    }

    #[test]
    fn an_answer_to_a_yes_can_say_more_later() {
        let yes = ApprovalAnswer::default();
        assert_eq!(serde_json::to_value(&yes).unwrap(), json!({}));
        let newer = json!({"changed": null, "opens": "https://example.com"});
        assert_eq!(
            serde_json::from_value::<ApprovalAnswer>(newer).unwrap(),
            yes
        );
    }

    #[test]
    fn an_answer_and_an_outcome_are_read_from_a_newer_gateway() {
        let outcome = json!({"end": "partly", "note": "Added Toy", "on": ["a"]});
        let answer =
            json!({"permission": PermissionId::made_at(1), "outcome": outcome, "later": 1});
        let answer: PermissionAnswer = serde_json::from_value(answer).unwrap();
        let outcome = answer.outcome.unwrap();
        assert_eq!(
            (outcome.end, &*outcome.note),
            (PermissionEnd::Unknown, "Added Toy")
        );
        assert!(!outcome.renews_agent);
    }

    #[test]
    fn this_version_can_show_every_part_there_is() {
        use crate::api::automations::{
            ApprovedEnvelope, AutomationQuestionKind, AutomationSchedule, ReportMode,
        };
        use crate::shared::Where;
        use meh_proto::{
            id::{ConnectorId, SpaceId},
            thread::ThreadTarget,
        };
        let line = Line::default();
        let question = Question {
            caution: Some("Unverified server.".to_owned()),
            extensions: vec![Asked {
                brings: vec![line.clone()],
                may: vec![line],
                ..Asked::default()
            }],
            source: Some(Source::default()),
            asker: Some(Asker::default()),
            skills: vec![RequestedSkill::default()],
            automation: Some(Box::new(AutomationQuestion {
                kind: AutomationQuestionKind::Create,
                owner: ThreadTarget::Space(SpaceId::made_at(1)),
                name: "Daily check".to_owned(),
                prompt: "Check CI".to_owned(),
                schedule: AutomationSchedule::Event {
                    whose: ConnectorId::made_at(1).into(),
                    name: "ticket.created".to_owned(),
                    arguments: json!({}),
                },
                active_hours: None,
                envelope: ApprovedEnvelope {
                    min_interval_ms: 3_600_000,
                    active_hours: None,
                    timezone: "UTC".to_owned(),
                    profile: None,
                    model: None,
                    effort: None,
                    on: Where::Anywhere,
                    target_project: None,
                    allow_pay_per_use: false,
                    report_mode: ReportMode::QuietUnlessFindings,
                },
                enabled: true,
            })),
            ..Question::default()
        };
        assert_eq!(question.format(), FORMAT);
        assert_eq!(Question::default().format(), 1);
    }

    #[test]
    fn an_automation_question_uses_format_3_and_can_be_approved() {
        use crate::api::automations::{
            ApprovedEnvelope, AutomationQuestionKind, AutomationSchedule, ReportMode,
        };
        use crate::shared::Where;
        use meh_proto::{
            id::{ConnectorId, SpaceId},
            thread::ThreadTarget,
        };
        let question = Question {
            automation: Some(Box::new(AutomationQuestion {
                kind: AutomationQuestionKind::Create,
                owner: ThreadTarget::Space(SpaceId::made_at(1)),
                name: "Daily check".to_owned(),
                prompt: "Check CI".to_owned(),
                schedule: AutomationSchedule::Interval {
                    every_ms: 3_600_000,
                },
                active_hours: None,
                envelope: ApprovedEnvelope {
                    min_interval_ms: 3_600_000,
                    active_hours: None,
                    timezone: "UTC".to_owned(),
                    profile: None,
                    model: None,
                    effort: None,
                    on: Where::Anywhere,
                    target_project: None,
                    allow_pay_per_use: false,
                    report_mode: ReportMode::QuietUnlessFindings,
                },
                enabled: true,
            })),
            ..Question::default()
        };
        assert_eq!(question.format(), 3);
        let mut of_an_event = question.clone();
        let automation = of_an_event.automation.as_mut().unwrap();
        automation.schedule = AutomationSchedule::Event {
            whose: ConnectorId::made_at(1).into(),
            name: "ticket.created".to_owned(),
            arguments: json!({}),
        };
        assert_eq!(of_an_event.format(), 5);
        let mut its = request();
        its["format"] = json!(question.format());
        let its: PermissionRequest = serde_json::from_value(its).unwrap();
        assert_eq!(its.may_approve(|_| true), MayApprove::Yes);

        let cautioned = Question {
            caution: Some("Unverified server.".to_owned()),
            ..Question::default()
        };
        assert_eq!(cautioned.format(), 4);
        assert_eq!(Question::default().format(), 1);
    }
}
