use meh_client::{
    client_state::ClientState,
    connectors::{
        self, Act, Row as ConnectorRow,
        tools::{Details, Only, Tool, Tools},
    },
    filter_threshold::is_many,
    formatting::count,
    query::{LiveQueries, Shows},
};
use meh_link::{
    api::{
        Scope,
        connectors::{GetConnector, SignOut, TryConnector},
        tools::GetConnectorTools,
    },
    servers::quoted,
    shared::ToolOwner,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServiceAct {
    SignIn,
    SwitchAccount,
    SignOut,
    Check,
    AddKey,
    SetKey { name: String },
}

impl ServiceAct {
    pub fn scope(&self) -> Scope {
        match self {
            Self::SignIn | Self::SwitchAccount => Scope::Manage,
            Self::SignOut | Self::Check | Self::AddKey | Self::SetKey { .. } => Scope::Admin,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Offered {
    #[serde(flatten)]
    pub act: ServiceAct,
    pub words: String,
}

impl Offered {
    fn new(act: ServiceAct, words: impl Into<String>) -> Self {
        let words = words.into();
        Self { act, words }
    }

    fn of(act: &Act) -> Self {
        match act {
            Act::SignIn => Self::new(ServiceAct::SignIn, "Sign in"),
            Act::SignInAgain => Self::new(ServiceAct::SignIn, "Sign in again"),
            Act::SwitchAccount => Self::new(ServiceAct::SwitchAccount, "Switch account"),
            Act::SignOut => Self::new(ServiceAct::SignOut, "Sign out"),
            Act::AddKey => Self::new(ServiceAct::AddKey, "Add a key…"),
            Act::SetKey(name) => Self::new(ServiceAct::SetKey { name: name.clone() }, "Set key…"),
            Act::ChangeKey(name) => {
                Self::new(ServiceAct::SetKey { name: name.clone() }, "Change key…")
            }
        }
    }

    fn in_the_menu(act: &Act) -> Self {
        let offered = Self::of(act);
        match act {
            Act::SetKey(name) => Self {
                words: format!("Set {}…", quoted(name)),
                ..offered
            },
            _ => offered,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Offers {
    pub main: Option<Offered>,
    pub more: Vec<Offered>,
}

impl Offers {
    pub fn has(&self, act: &ServiceAct) -> bool {
        self.main.iter().chain(&self.more).any(|it| it.act == *act)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    SigningOut,
    Checking,
}

impl Doing {
    pub fn of(board: &ClientState, owner: ToolOwner) -> Option<Self> {
        if board.is_doing(|its: &SignOut| its.connector == owner) {
            return Some(Self::SigningOut);
        }
        let is_checking = board.is_doing(|its: &TryConnector| its.connector == owner);
        is_checking.then_some(Self::Checking)
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::SigningOut => "Signing out",
            Self::Checking => "Checking",
        }
    }
}

pub struct Services<'a> {
    pub in_browser: Option<ToolOwner>,
    pub may: &'a dyn Fn(Scope) -> bool,
    pub doing: &'a dyn Fn(ToolOwner) -> Option<Doing>,
    pub stale: bool,
}

impl Services<'_> {
    pub fn may(&self, scope: Scope) -> bool {
        (self.may)(scope)
    }

    pub fn is_checking(&self, row: &ConnectorRow) -> bool {
        row.is_being_tried || (self.doing)(row.id) == Some(Doing::Checking)
    }

    pub fn problems<'a>(&self, row: &'a ConnectorRow) -> &'a [String] {
        match self.is_checking(row) {
            true => &[],
            false => &row.problems,
        }
    }

    pub fn offers(&self, row: &ConnectorRow) -> Offers {
        let is_signing_out = (self.doing)(row.id) == Some(Doing::SigningOut);
        if self.stale || is_signing_out || self.in_browser == Some(row.id) {
            return Offers::default();
        }
        let is_apart = |act: &&Act| matches!(act, Act::SignOut | Act::SwitchAccount);
        let acts = &row.way_in.acts;
        let in_the_menu = &row.in_the_menu;
        let main = acts.iter().find(|act| !is_apart(act));
        let sign_in = in_the_menu.iter().find(|act| **act == Act::SignIn);
        let main = main.or(sign_in);
        let can_check = match row.id {
            ToolOwner::Connector(_) => true,
            ToolOwner::Extension(_) => !row.problems.is_empty(),
        };
        let check = can_check && !self.is_checking(row);
        let check = check.then(|| Offered::new(ServiceAct::Check, "Check again"));
        let switch = acts.iter().filter(|act| **act == Act::SwitchAccount);
        let sign_out = acts.iter().filter(|act| **act == Act::SignOut);
        let others = in_the_menu.iter().filter(|act| Some(*act) != main);
        let more = check
            .into_iter()
            .chain(switch.chain(sign_out).map(Offered::of))
            .chain(others.map(Offered::in_the_menu));
        let may = |it: &Offered| self.may(it.act.scope());
        Offers {
            main: main.map(Offered::of).filter(may),
            more: more.filter(may).collect(),
        }
    }
}

pub fn signs_in(row: &ConnectorRow) -> bool {
    let mut acts = row.way_in.acts.iter().chain(&row.in_the_menu);
    acts.any(|act| matches!(act, Act::SignIn | Act::SignInAgain))
}

pub fn offers_key(row: &ConnectorRow, act: &ServiceAct) -> bool {
    let mut acts = row.way_in.acts.iter().chain(&row.in_the_menu);
    acts.any(|its| match (its, act) {
        (Act::AddKey, ServiceAct::AddKey) => true,
        (Act::SetKey(its) | Act::ChangeKey(its), ServiceAct::SetKey { name }) => its == name,
        _ => false,
    })
}

#[derive(Default)]
pub struct ServicePage {
    owner: Option<ToolOwner>,
    pages: LiveQueries<GetConnector>,
    tools: LiveQueries<GetConnectorTools>,
    told: Option<Value>,
}

impl ServicePage {
    pub fn looks_at(&mut self, owner: Option<ToolOwner>) {
        *self = Self {
            owner,
            ..Self::default()
        };
    }

    pub fn is_shut_out(&mut self) -> Option<Value> {
        self.told.take()?;
        let owner = self.owner?;
        (self.pages, self.tools) = Default::default();
        Some(said(owner, &[], None))
    }

    pub fn looks_again(&self) {
        self.pages.asks_again();
        self.tools.asks_again();
    }

    pub fn news(
        &mut self,
        board: &ClientState,
        its: &Services,
        is_looked_at: bool,
    ) -> Option<Value> {
        let owner = self.owner?;
        let row = connectors::row_of(&board.index, owner);
        let row = row.filter(|_| its.may(Scope::Admin));
        let said = match &row {
            Some(row) => self.said(board, row, its, is_looked_at),
            None => {
                self.pages.are(board, None);
                self.tools.are(board, None);
                said(owner, &[], None)
            }
        };
        if self.told.as_ref() == Some(&said) {
            return None;
        }
        self.told = Some(said.clone());
        Some(said)
    }

    fn said(
        &mut self,
        board: &ClientState,
        row: &ConnectorRow,
        its: &Services,
        is_looked_at: bool,
    ) -> Value {
        let asks = connectors::page_of(&board.index, row.id);
        self.pages.are(board, asks);
        let page = asks.map(|asks| match is_looked_at {
            true => self.pages.now(&asks),
            false => self.pages.without_drawing(&asks),
        });
        let page = page.as_ref().and_then(Shows::here);
        let asks = connectors::tools_of(&board.index, row.id, page.map(|page| &**page));
        self.tools.are(board, asks);
        let described = asks.map(|asks| match is_looked_at {
            true => self.tools.now(&asks),
            false => self.tools.without_drawing(&asks),
        });
        let Some(page) = page else {
            return said(row.id, &[], None);
        };
        let described = described.as_ref().and_then(Shows::here);
        let described = described.map(|its| Tools::from(&**its));
        let described = described.filter(|its| its.are_of(page));
        let says_who = described.is_some();
        let tools = described.unwrap_or_else(|| Tools::named(page));
        let scopes = match its.in_browser == Some(row.id) {
            true => vec![],
            false => connectors::scopes(page),
        };
        let tools = row
            .has_answered
            .then(|| tools_view(&tools, &row.name, says_who));
        said(row.id, &scopes, tools)
    }
}

fn said(owner: ToolOwner, scopes: &[String], tools: Option<Value>) -> Value {
    let brief = connectors::scopes_in_brief(scopes);
    let all = scopes.join(" ");
    json!({
        "heard": "service",
        "owner": owner,
        "access": (!scopes.is_empty()).then(|| json!({
            "brief": brief,
            "all": (all != brief).then_some(&all),
        })),
        "tools": tools,
    })
}

fn tools_view(tools: &Tools, server: &str, says_who: bool) -> Value {
    let kinds = tools.kinds();
    let all = tools.all.iter().map(|tool| tool_view(tool, server, &kinds));
    json!({
        "count": match tools.count() {
            0 => "No tools".to_owned(),
            its => count(its as u64, "tool"),
        },
        "can_change": tools.how_many_can_change(),
        "about": says_who.then(|| format!("Descriptions from {server}")),
        "search": is_many(tools.count()),
        "kinds": kinds.iter().map(|kind| kind.words()).collect::<Vec<_>>(),
        "left_out": (tools.left_out > 0)
            .then(|| format!("And {}", count(tools.left_out as u64, "more tool"))),
        "all": all.collect::<Vec<_>>(),
    })
}

fn tool_view(tool: &Tool, server: &str, kinds: &[Only]) -> Value {
    let kind = kinds
        .iter()
        .find(|kind| **kind != Only::All && tool.is(**kind));
    json!({
        "name": tool.name,
        "brief": tool.in_brief,
        "tag": tool.tag(),
        "kind": kind.map(|kind| kind.words()),
        "details": tool.details.as_ref().map(|its| details_view(its, server)),
    })
}

fn details_view(its: &Details, server: &str) -> Value {
    let takes = its.takes.iter().map(|one| {
        json!({
            "name": one.name,
            "is": one.is,
            "about": one.about,
            "choices": one.choices,
        })
    });
    json!({
        "says": its.says(server),
        "about": its.about,
        "takes": takes.collect::<Vec<_>>(),
        "is_shortened": its.is_shortened,
    })
}

#[cfg(test)]
impl Services<'static> {
    pub fn for_a_phone() -> Self {
        Self {
            in_browser: None,
            may: &|scope| meh_link::pairing::DeviceKind::Phone.default_may(scope),
            doing: &|_| None,
            stale: false,
        }
    }

    pub fn that_only_reads() -> Self {
        Self {
            may: &|scope| scope == Scope::Read,
            ..Self::for_a_phone()
        }
    }

    pub fn for_an_admin() -> Self {
        Self {
            may: &|_| true,
            ..Self::for_a_phone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;
    use meh_link::{
        api::{
            Index,
            connectors::{Act as Can, ConnectorPage, ConnectorState, Key, KeyGoes, Trouble, WayIn},
            tools::{Claim, ConnectorTool, ConnectorTools, Parameter},
        },
        shared::{Connector, McpServer, ProjectScope},
    };
    use meh_proto::id::ConnectorId;

    const KEY: &str = "acme_key";

    fn with(state: ConnectorState) -> (Index, ToolOwner) {
        let (mut index, id) = (Index::default(), ConnectorId::made_at(1));
        let acme = Connector {
            name: "Acme".into(),
            server: McpServer::Http {
                url: "https://mcp.acme.dev/mcp".into(),
                secrets: Default::default(),
                sign_in: false,
            },
            used_in: ProjectScope::default(),
        };
        index.state.connectors.insert(id, acme);
        index.connectors.insert(id, state);
        (index, id.into())
    }

    fn signed_in() -> ConnectorState {
        ConnectorState {
            way_in: WayIn::SignedIn {
                who: Some("ada@acme.dev".into()),
                since_ms: None,
            },
            can: vec![
                Can::SignOut,
                Can::SwitchAccount,
                Can::AddKey {
                    as_a: KeyGoes::Header,
                },
            ],
            has_answered: true,
            ..ConnectorState::default()
        }
    }

    fn with_a_key() -> ConnectorState {
        let key = |name: &str| Key {
            name: name.into(),
            shown_as: "X-API-Key".into(),
            ..Key::default()
        };
        ConnectorState {
            way_in: WayIn::Keys {
                each: vec![key(KEY)],
            },
            can: vec![Can::SetKey { name: KEY.into() }],
            ..ConnectorState::default()
        }
    }

    fn wants_a_key() -> ConnectorState {
        ConnectorState {
            way_in: WayIn::WantsKey {
                name: KEY.into(),
                shown_as: "X-API-Key".into(),
            },
            can: vec![Can::SetKey { name: KEY.into() }],
            ..ConnectorState::default()
        }
    }

    fn account(state: ConnectorState, its: &Services) -> Value {
        let (index, _) = with(state);
        settings::connectors(&index, its)[0]["account"].clone()
    }

    fn words(account: &Value) -> (Option<&str>, Vec<&str>) {
        let more = account["more"].as_array().unwrap().iter();
        let more = more.map(|it| it["words"].as_str().unwrap());
        (account["main"]["words"].as_str(), more.collect())
    }

    #[test]
    fn a_signed_in_account_offers_what_the_phones_scopes_allow() {
        let offers = |its: &Services| account(signed_in(), its);
        let admin = offers(&Services::for_an_admin());
        let all = vec!["Check again", "Switch account", "Sign out", "Add a key…"];
        assert_eq!(words(&admin), (None, all));
        assert_eq!(admin["more"][1]["kind"], "switch_account");
        let usual = offers(&Services::for_a_phone());
        assert_eq!(words(&usual), (None, vec!["Switch account"]));
        assert_eq!(words(&offers(&Services::that_only_reads())), (None, vec![]));
        let stale = Services {
            stale: true,
            ..Services::for_an_admin()
        };
        assert_eq!(words(&offers(&stale)), (None, vec![]));
    }

    #[test]
    fn only_an_admin_sets_a_key_and_others_hear_where_to() {
        let its = account(wants_a_key(), &Services::for_an_admin());
        assert_eq!(its["main"]["words"], "Set key…");
        assert_eq!(its["main"]["name"], KEY);
        assert_eq!(its["desktop_note"], Value::Null);
        let its = account(wants_a_key(), &Services::for_a_phone());
        assert_eq!(its["main"], Value::Null);
        assert_eq!(its["desktop_note"], "Set the key in the desktop app.");

        let its = account(with_a_key(), &Services::for_an_admin());
        assert_eq!(its["main"]["words"], "Change key…");
        let its = account(with_a_key(), &Services::for_a_phone());
        assert_eq!(words(&its), (None, vec![]));
        assert_eq!(its["desktop_note"], Value::Null, "nothing waits for it");
    }

    #[test]
    fn nothing_else_starts_while_it_signs_in_or_out() {
        let in_the_browser = |state: ConnectorState| {
            let (index, owner) = with(state);
            let its = Services {
                in_browser: Some(owner),
                ..Services::for_an_admin()
            };
            settings::connectors(&index, &its)[0]["account"].clone()
        };
        let its = in_the_browser(signed_in());
        assert_eq!(words(&its), (None, vec![]));
        assert_eq!(its["words"], "Signed in as ada@acme.dev");
        assert_eq!(its["about"], "Finish in your browser");
        let first = ConnectorState {
            way_in: WayIn::NotSignedIn,
            can: vec![Can::SignIn],
            ..ConnectorState::default()
        };
        let its = in_the_browser(first);
        assert_eq!(its["words"], "Finish in your browser");
        assert_eq!(its["about"], "");

        let leaves = Services {
            doing: &|_| Some(Doing::SigningOut),
            ..Services::for_an_admin()
        };
        let its = account(signed_in(), &leaves);
        assert_eq!(words(&its), (None, vec![]));
        assert_eq!(its["doing"], "Signing out");
    }

    #[test]
    fn a_check_hides_what_failed_and_cant_start_twice() {
        let broken = ConnectorState {
            trouble: vec![Trouble {
                what: "it timed out".into(),
                ..Trouble::default()
            }],
            ..signed_in()
        };
        let shown = |its: &Services| {
            let (index, _) = with(broken.clone());
            settings::connectors(&index, its)[0].clone()
        };
        let its = shown(&Services::for_an_admin());
        assert_eq!(its["problems"], json!(["It timed out"]));
        assert_eq!(its["account"]["is_checking"], false);
        let checks = Services {
            doing: &|_| Some(Doing::Checking),
            ..Services::for_an_admin()
        };
        let its = shown(&checks);
        assert_eq!(its["problems"], json!([]));
        assert_eq!(its["account"]["is_checking"], true);
        let (_, more) = words(&its["account"]);
        assert!(!more.contains(&"Check again"), "{more:?}");
        assert!(more.contains(&"Sign out"), "{more:?}");
    }

    #[test]
    fn a_service_shows_its_scopes_and_what_its_tools_say() {
        let page = ConnectorPage {
            scopes: (1..=14).map(|at| format!("s{at}")).collect(),
            ..ConnectorPage::default()
        };
        let (_, owner) = with(signed_in());
        let shown = said(owner, &connectors::scopes(&page), None);
        let brief = shown["access"]["brief"].as_str().unwrap();
        assert!(brief.ends_with("s12 and 2 more"), "{brief}");
        assert!(shown["access"]["all"].as_str().unwrap().ends_with("s14"));
        assert_eq!(said(owner, &[], None)["access"], Value::Null);

        let tool = |name: &str, claims| ConnectorTool {
            name: name.into(),
            about: format!("What {name} does"),
            takes: vec![Parameter {
                name: "id".into(),
                is_optional: true,
                ..Parameter::default()
            }],
            claims,
            ..ConnectorTool::default()
        };
        let its = Tools::from(&ConnectorTools {
            tools: vec![
                tool("find", Claim::OnlyReads),
                tool("drop", Claim::Destructive),
            ],
            left_out: 1,
            ..ConnectorTools::default()
        });
        let shown = tools_view(&its, "Acme", true);
        assert_eq!(shown["count"], "3 tools");
        assert_eq!(shown["left_out"], "And 1 more tool");
        assert_eq!(shown["can_change"], "1 listed as changing data");
        assert_eq!(shown["kinds"], json!(["All", "Only read", "Can change"]));
        assert_eq!(shown["all"][0]["kind"], "Only read");
        assert_eq!(shown["all"][1]["tag"], "Destructive");
        let details = &shown["all"][1]["details"];
        assert_eq!(
            details["says"],
            "Acme lists this tool as able to overwrite or delete data."
        );
        assert_eq!(details["takes"][0]["is"], "optional");
    }
}
