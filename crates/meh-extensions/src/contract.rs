use super::*;
use meh_proto::{extension::Notes, id::ThreadId};
use proptest::{
    collection::{btree_map, vec},
    prelude::*,
    sample::select,
    test_runner::{Config, RngSeed},
};
use serde_json::{Map, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

const PARTS: [&str; 23] = [
    "column",
    "heading",
    "text",
    "quiet",
    "markdown",
    "facts",
    "rows",
    "graph",
    "diff",
    "code",
    "file",
    "buttons",
    "input",
    "nothing",
    "table",
    "pick",
    "bars",
    "meter",
    "shares",
    "page",
    "terminal",
    "pull_request",
    "something_new",
];
const FIELDS: [&str; 27] = [
    "view", "text", "title", "children", "rows", "buttons", "button", "label", "does", "action",
    "open", "thread", "url", "path", "line", "head", "boxes", "ask", "confirm", "counts", "find",
    "options", "value", "code", "up", "detail", "saves",
];
const METHODS: [&str; 16] = [
    "changes",
    "diff",
    "list",
    "read",
    "branch",
    "subthreads",
    "send",
    "start",
    "keep",
    "choose",
    "threads",
    "get",
    "post",
    "send_threads_to",
    "find",
    "ask",
];

fn alike(cases: u32) -> Config {
    let usual = Config::default();
    let asked = std::env::var_os("PROPTEST_CASES").map(|_| usual.cases);
    let cases = asked.unwrap_or(cases);
    let rng_seed = match usual.rng_seed {
        RngSeed::Random => RngSeed::Fixed(515),
        chosen @ RngSeed::Fixed(_) => chosen,
    };
    Config {
        cases,
        rng_seed,
        failure_persistence: None,
        ..usual
    }
}

fn words() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => select(PARTS.to_vec()).prop_map(str::to_owned),
        2 => "[a-z/.]{0,12}",
        1 => any::<String>(),
    ]
}

fn anything() -> impl Strategy<Value = Value> {
    let one = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i32>().prop_map(Value::from),
        words().prop_map(Value::from),
    ];
    one.prop_recursive(4, 48, 6, |inner| {
        let field = select(FIELDS.to_vec()).prop_map(str::to_owned);
        let object = btree_map(field, inner.clone(), 0..6);
        prop_oneof![
            vec(inner.clone(), 0..5).prop_map(Value::from),
            object
                .clone()
                .prop_map(|its| Value::from(Map::from_iter(its))),
            (select(PARTS.to_vec()), object).prop_map(|(part, its)| {
                let mut its = Map::from_iter(its);
                its.insert("view".to_owned(), part.into());
                its.into()
            }),
        ]
    })
}

fn button() -> impl Strategy<Value = Value> {
    let asks = prop_oneof![5 => Just(Value::Null), 1 => Just(json!({"label": "Name"}))];
    (words(), any::<bool>(), anything(), asks).prop_map(|(label, acts, about, ask)| match acts {
        true => json!({"label": label, "action": about, "ask": ask}),
        false => json!({"label": label, "link": label}),
    })
}

fn row() -> impl Strategy<Value = Value> {
    let link = prop_oneof![3 => Just(Value::Null), 1 => words().prop_map(Value::from)];
    let row = (
        words(),
        words(),
        anything(),
        link,
        vec(button(), 0..3),
        any::<(u32, u32)>(),
    );
    row.prop_map(|(title, detail, open, thread, buttons, counts)| {
        json!({"title": title, "detail": detail, "open": open, "thread": thread,
            "buttons": buttons, "counts": counts})
    })
}

fn a_view() -> impl Strategy<Value = Value> {
    let says = (
        select(vec!["heading", "text", "quiet", "markdown"]),
        words(),
    );
    let file = (
        select(vec!["diff", "code", "file"]),
        words(),
        words(),
        any::<bool>(),
    );
    let table = (2..7_usize).prop_flat_map(|wide| {
        (
            vec(words(), wide),
            vec(vec(words(), wide), 0..4),
            any::<bool>(),
        )
    });
    let one = prop_oneof![
        says.prop_map(|(view, text)| json!({"view": view, "text": text})),
        file.prop_map(
            |(view, path, text, saves)| json!({"view": view, "path": path, "text": text, "saves": saves})
        ),
        vec((words(), words()), 0..4).prop_map(|rows| json!({"view": "facts", "rows": rows})),
        vec(row(), 0..4).prop_map(|rows| json!({"view": "rows", "rows": rows})),
        vec(button(), 0..4).prop_map(|all| json!({"view": "buttons", "buttons": all})),
        vec(any::<i32>().prop_map(|its| f64::from(its) / 4.0), 0..5).prop_map(
            |all| json!({"view": "bars", "label": "", "values": all, "first": "", "last": ""})
        ),
        table.prop_map(|(head, mut rows, is_uneven)| {
            rows.iter_mut()
                .take(usize::from(is_uneven))
                .for_each(|row| drop(row.pop()));
            json!({"view": "table", "head": head, "rows": rows})
        }),
        Just(json!({"view": "terminal", "terminal": "1"})),
        words().prop_map(|url| json!({"view": "page", "url": url})),
        words().prop_map(|view| json!({ "view": view })),
    ];
    one.prop_recursive(3, 24, 4, |inner| {
        vec(inner, 0..4).prop_map(|all| json!({"view": "column", "children": all}))
    })
}

fn thread() -> Thread {
    Thread {
        id: ThreadId::made_at(1),
        title: "Fix the parser".into(),
        project: "calc".into(),
        is_chat: false,
        pull_request: None,
        github: None,
        notes: Notes::new(),
        choices: Notes::new(),
    }
}

fn made(scopes: &Value, code: &str) -> Extension {
    let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": {
        "api": 9, "panel": {"name": "Toy", "icon": "box"}, "scopes": scopes,
    }}});
    let code = format!(
        "import {{ extension, ui }} from \"meh\";\nexport default extension({{ {code} }});"
    );
    Extension::read(&Package::new(manifest.to_string(), code)).unwrap()
}

fn now<T>(it: impl Future<Output = T>) -> T {
    let one = tokio::runtime::Builder::new_current_thread().build();
    one.unwrap().block_on(it)
}

#[track_caller]
fn is_fit_to_show(drawn: &Result<Drawn, String>) {
    let Ok(Drawn { view, .. }) = drawn else {
        return;
    };
    assert!(!view.is_only_for_meh(), "{view:?}");
    assert_eq!(view.mistake(), None, "{view:?}");
    let sent = serde_json::to_string(view).unwrap();
    let read: View = serde_json::from_str(&sent).unwrap();
    assert_eq!(read, *view, "a client reads another one");
    let _ = view.in_words();
}

#[test]
fn whatever_it_returns_a_client_can_show_or_is_told_why_not() {
    let it = made(
        &json!({"read": ["code"]}),
        "panel: (thread, at) => at as never",
    );
    let nothing = |_: Ask| async { Err("there's nothing here".to_owned()) };
    let shown = RefCell::new(0);
    proptest!(alike(1024), |(at in prop_oneof![3 => a_view(), 1 => anything()])| {
        let drawn = now(it.panel(&thread(), &Call::Panel { at }, nothing));
        *shown.borrow_mut() += u32::from(drawn.is_ok());
        let files = drawn.iter().flat_map(|its| its.view.files());
        for path in files {
            let look = Look::Read { path: path.to_owned() };
            prop_assert!(it.is.scopes.looks(&look), "{path}");
        }
        is_fit_to_show(&drawn);
    });
    assert!(shown.into_inner() > 300, "too few of them could be shown");
}

struct Needs {
    scope: Option<&'static str>,
    only_in: &'static [&'static str],
}

fn needs(ask: &Ask) -> Needs {
    const BESIDE: &[&str] = &["glance", "panel", "act", "click"];
    const CLICKED: &[&str] = &["act", "click"];
    let (scope, only_in): (_, &[_]) = match ask {
        Ask::Look(Look::Read { .. } | Look::List { .. }) => (Some("read"), BESIDE),
        Ask::Look(Look::Changes | Look::Diff { .. }) => (Some("changes"), BESIDE),
        Ask::Look(Look::Branch) => (None, BESIDE),
        Ask::Look(Look::Find { .. }) => (None, &[]),
        Ask::List(List::Subthreads) => (Some("threads"), &["panel", "act", "click"]),
        Ask::List(List::Threads) => (Some("threads"), &["page"]),
        Ask::Say(Say::Send { .. } | Say::Start { .. }) => (Some("say"), CLICKED),
        Ask::Say(Say::Keep { .. } | Say::Choose { .. }) => (None, CLICKED),
        Ask::Account(OfAccount::Get { .. }) => (None, &["settings", "page_of_account"]),
        Ask::Account(OfAccount::Post { .. }) => (Some("settings_writes"), &["click_in_settings"]),
        Ask::Account(OfAccount::SendThreadsTo { .. }) => {
            (Some("sends_threads"), &["click_in_settings"])
        }
    };
    Needs { scope, only_in }
}

fn that_may(has: &BTreeSet<&str>, page_of: &str) -> Extension {
    let scopes = ["read", "changes", "threads", "say"].map(|name| (name, has.contains(name)));
    let manifest = json!({"name": "toy", "description": "", "extensions": {"tools.meh": {
        "api": 3,
        "panel": {"name": "Toy", "icon": "box"},
        "page": {"name": "Toy", "icon": "box", "of": page_of},
        "settings": true,
        "settings_writes": has.contains("settings_writes"),
        "sends_threads": has.contains("sends_threads"),
        "scopes": BTreeMap::from(scopes),
        "account": {
            "authorize": "https://acme.dev/authorize",
            "token": "https://acme.dev/token",
            "client": "c1",
            "hosts": {"acme.dev": "Bearer"},
        },
    }}});
    let code = "import { extension, ui } from \"meh\";
        const does = (its, { does, about }) => its[does](...about);
        const shows = async (its, at) => ui.text(`${await does(its, at)}`);
        export default extension({
            panel: (thread, at) => at ? shows(thread, at) : ui.text(\"\"),
            glance: (thread) => does(thread, JSON.parse(thread.title)),
            page: shows,
            settings: shows,
            actions: { go: does },
            settings_actions: { go: does },
        });";
    Extension::read(&Package::new(manifest.to_string(), code)).unwrap()
}

#[test]
fn whatever_it_asks_for_only_what_it_may_gets_through() {
    const SCOPES: [&str; 6] = [
        "read",
        "changes",
        "threads",
        "say",
        "settings_writes",
        "sends_threads",
    ];
    const CALLS: [&str; 8] = [
        "glance",
        "panel",
        "act",
        "click",
        "page",
        "page_of_account",
        "settings",
        "click_in_settings",
    ];
    let through = RefCell::new(BTreeSet::new());
    proptest!(alike(1024), |(
        has in vec(any::<bool>(), SCOPES.len()),
        does in select(METHODS.to_vec()),
        about in vec(anything(), 0..3),
        call in select(CALLS.to_vec()),
    )| {
        let has: BTreeSet<_> = SCOPES.into_iter().zip(has).filter(|(_, on)| *on).map(|(name, _)| name).collect();
        let it = that_may(&has, if call == "page_of_account" { "account" } else { "project" });
        let asked = RefCell::new(vec![]);
        let host = |ask: Ask| {
            asked.borrow_mut().push(ask);
            async { Ok(json!({"status": 200, "json": 1, "requests": 1})) }
        };
        let its = json!({"does": does, "about": about});
        let thread = Thread { title: its.to_string(), ..thread() };
        let go = "go".to_owned();
        now(async {
            let at = Value::Null;
            match call {
                "glance" => drop(it.glance(&thread, host).await),
                "panel" => is_fit_to_show(&it.panel(&thread, &Call::Panel { at: its }, host).await),
                "act" => is_fit_to_show(&it.panel(&thread, &Call::Act { does: go, about: its, at }, host).await),
                "click" => drop(it.click(&thread, (go, its), host).await),
                "page" => is_fit_to_show(&it.page(&project(), its, host).await),
                "page_of_account" => is_fit_to_show(&it.page_of_account(&in_account(), its, host).await),
                "settings" => drop(it.settings(&in_account(), Some(its), host).await),
                _ => drop(it.click_in_settings(&in_account(), go, Some(its), host).await),
            }
        });
        for ask in asked.into_inner() {
            let Needs { scope, only_in } = needs(&ask);
            prop_assert!(scope.is_none_or(|scope| has.contains(scope)), "{ask:?} with {has:?}");
            prop_assert!(only_in.contains(&call), "{ask:?} in {call}");
            through.borrow_mut().insert(call);
        }
    });
    let through = through.into_inner();
    assert_eq!(through, CALLS.into(), "each may ask for something");
}

fn project() -> Project {
    Project {
        id: ProjectId::made_at(1),
        name: "calc".into(),
    }
}

fn in_account() -> InAccount {
    InAccount {
        sign_in: "1".into(),
        account: Account {
            signed_in: true,
            user_id: Some("7".into()),
        },
        sends_to: None,
    }
}

#[test]
fn ours_answer_whatever_they_are_told_and_work_afterwards() {
    let all = meh_bundle::names().map(|name| Extension::kept(name, &meh_bundle::package(name)));
    let all: Vec<_> = all.map(Result::unwrap).collect();
    let panels = all.iter().filter(|it| it.is.panel.is_some());
    let pages = all.iter().filter(|it| it.is.page_of_a_project().is_some());
    let accounts = all.iter().filter(|it| it.is.settings);
    let (panels, pages, accounts) = (
        panels.collect::<Vec<_>>(),
        pages.collect::<Vec<_>>(),
        accounts.collect::<Vec<_>>(),
    );
    assert!(panels.len() >= 2 && !pages.is_empty() && !accounts.is_empty());
    let (project, its) = (project(), in_account());
    let account_pages = all
        .iter()
        .filter(|it| it.is.page_of_its_account().is_some());
    let account_pages: Vec<_> = account_pages.collect();
    assert!(!account_pages.is_empty());
    proptest!(alike(96), |(at in anything(), says in vec(prop::result::maybe_err(anything(), Just(())), 1..6))| {
        let next = RefCell::new(says.into_iter().map(|its| its.map_err(|()| "no luck".to_owned())).cycle());
        let host = |ask: Ask| {
            let said = next.borrow_mut().next().unwrap();
            async move {
                match ask {
                    Ask::Account(_) => said.map(|json| json!({"status": 200, "json": json, "requests": 1})),
                    _ => said,
                }
            }
        };
        for it in &panels {
            let call = Call::Panel { at: at.clone() };
            is_fit_to_show(&now(it.panel(&thread(), &call, host)));
            let _ = now(it.glance(&thread(), host));
        }
        for it in &pages {
            is_fit_to_show(&now(it.page(&project, at.clone(), host)));
        }
        for it in &account_pages {
            is_fit_to_show(&now(it.page_of_account(&its, at.clone(), host)));
        }
        for it in &accounts {
            let up = Value::Null;
            let view = now(it.settings(&its, Some(at.clone()), host));
            is_fit_to_show(&view.map(|view| Drawn { view, up }));
        }
    });
    let empty = |ask: Ask| async move {
        Ok(match ask {
            Ask::Look(Look::Changes | Look::List { .. }) | Ask::List(_) => json!([]),
            _ => Value::Null,
        })
    };
    for it in panels {
        let call = Call::Panel { at: Value::Null };
        let drawn = now(it.panel(&thread(), &call, empty));
        assert!(drawn.is_ok(), "{}: {drawn:?}", it.id);
    }
    for it in pages {
        let drawn = now(it.page(&project, Value::Null, empty));
        assert!(drawn.is_ok(), "{}: {drawn:?}", it.id);
    }
    for it in accounts {
        let signed_out = now(it.settings(&InAccount::default(), None, empty));
        assert!(signed_out.is_ok(), "{}: {signed_out:?}", it.id);
    }
}
