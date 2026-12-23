use super::*;
use meh_proto::{extension::Notes, id::ThreadId};
use proptest::{
    collection::{btree_map, vec},
    prelude::*,
    sample::select,
    test_runner::{Config, RngSeed},
};
use serde_json::{Map, json};
use std::cell::RefCell;

const PARTS: [&str; 22] = [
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
const FIELDS: [&str; 26] = [
    "view", "text", "title", "children", "rows", "buttons", "button", "label", "does", "action",
    "open", "thread", "url", "path", "line", "head", "boxes", "ask", "confirm", "counts", "find",
    "options", "value", "code", "up", "detail",
];
const METHODS: [&str; 10] = [
    "changes", "diff", "list", "read", "find", "branch", "send", "start", "keep", "choose",
];

fn alike(cases: u32) -> Config {
    let usual = Config::default();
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
    let file = (select(vec!["diff", "code"]), words(), words());
    let table = (2..7_usize).prop_flat_map(|wide| {
        (
            vec(words(), wide),
            vec(vec(words(), wide), 0..4),
            any::<bool>(),
        )
    });
    let one = prop_oneof![
        says.prop_map(|(view, text)| json!({"view": view, "text": text})),
        file.prop_map(|(view, path, text)| json!({"view": view, "path": path, "text": text})),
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
        "api": 1, "panel": {"name": "Toy", "icon": "box"}, "scopes": scopes,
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
    let it = made(&json!({}), "panel: (thread, at) => at as never");
    let nothing = |_: Ask| async { Err("there's nothing here".to_owned()) };
    let shown = RefCell::new(0);
    proptest!(alike(1024), |(at in prop_oneof![3 => a_view(), 1 => anything()])| {
        let drawn = now(it.panel(&thread(), &Call::Panel { at }, nothing));
        *shown.borrow_mut() += u32::from(drawn.is_ok());
        is_fit_to_show(&drawn);
    });
    assert!(shown.into_inner() > 300, "too few of them could be shown");
}

#[test]
fn whatever_it_asks_for_only_what_it_may_gets_through() {
    let scopes = ["read", "changes", "threads", "say"];
    let code =
        "async panel(thread, at) { return ui.text(`${await thread[at.does](...at.about)}`); },
        actions: { go: (thread, about) => thread[about.does](...about.about) }";
    let through = RefCell::new(0);
    proptest!(alike(256), |(
        has in vec(any::<bool>(), scopes.len()),
        does in select(METHODS.to_vec()),
        about in vec(anything(), 0..3),
        is_a_click in any::<bool>(),
    )| {
        let its: Map<_, _> = scopes.iter().zip(has).map(|(name, on)| ((*name).to_owned(), on.into())).collect();
        let it = made(&its.into(), code);
        let asked = RefCell::new(vec![]);
        let host = |ask: Ask| {
            asked.borrow_mut().push(ask);
            async { Ok(Value::Null) }
        };
        let its = json!({"does": does, "about": about});
        let call = match is_a_click {
            true => Call::Act { does: "go".to_owned(), about: its, at: json!({"does": "nope", "about": []}) },
            false => Call::Panel { at: its },
        };
        is_fit_to_show(&now(it.panel(&thread(), &call, host)));
        for ask in asked.into_inner() {
            *through.borrow_mut() += 1;
            prop_assert!(ask.is_allowed(&it.is), "{ask:?}");
            prop_assert!(ask.is_for(&call), "{ask:?}");
            prop_assert!(is_a_click || !matches!(ask, Ask::Say(_)), "{ask:?}");
        }
    });
    assert!(
        through.into_inner() > 20,
        "too few of them asked for something"
    );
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
    let project = Project {
        id: ProjectId::made_at(1),
        name: "calc".into(),
    };
    let its = InAccount {
        sign_in: "1".into(),
        account: Account {
            signed_in: true,
            user_id: Some("7".into()),
        },
        sends_to: None,
    };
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
}
