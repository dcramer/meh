use super::*;
use meh_proto::extension::API;
use std::time::Duration;

fn toy(ours: Value, main: &str) -> Package {
    let mut its = json!({"api": API, "scopes": {"read": true, "changes": true, "say": true, "threads": true}});
    let more = ours.as_object().unwrap().clone();
    its.as_object_mut().unwrap().extend(more);
    let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": its}});
    let code = format!("import {{ extension, ui }} from \"meh\";\n{main}");
    Package::new(manifest.to_string(), code)
}

fn named() -> Value {
    json!({"name": "Toy", "icon": "box"})
}

fn a_panel(draws: &str) -> Package {
    let main = format!(
        "export const twice = (it: number) => it * 2;\nexport default extension({{ panel: {{ {draws} }} }});"
    );
    toy(json!({"panel": named()}), &main)
}

fn runs(package: &Package, test: &str) -> Vec<Ran> {
    let test = format!("import {{ assert, render, test }} from \"meh/test\";\n{test}");
    TestRunner::of(package, &test).unwrap().tests().unwrap()
}

fn once(package: &Package, body: &str) -> Result<(), String> {
    let mut all = runs(
        package,
        &format!("test(\"it\", async () => {{\n{body}\n}});"),
    );
    all.pop().unwrap().failed.map_or(Ok(()), Err)
}

const DRAWS: &str = "render: async (thread) => ui.rows((await thread.changes()).map(({ path }) => ({ title: path })))";

#[test]
fn a_test_draws_with_what_it_pretends_and_says_where_it_went_wrong() {
    let it = a_panel(DRAWS);
    let test = "import { twice } from \"../tools.meh/main.ts\";
const thread = { changes: [{ path: \"cart.ts\", added: 3, removed: 2 }] };
test(\"it's drawn\", async () => {
  const panel = await render.panel({ thread });
  assert.match(panel.text, /cart\\.ts/);
  assert.deepEqual(panel.data, { view: \"rows\", rows: [{ title: \"cart.ts\" }] });
});
test(\"a function\", () => assert.equal(twice(2), 5));
test(\"a drawing\", async () => {
  const { data } = await render.panel({ thread });
  assert.deepEqual(data, { view: \"rows\", rows: [{ title: \"b.ts\" }] }, \"its rows\");
});";
    let said: Vec<_> = runs(&it, test).into_iter().map(|ran| ran.failed).collect();
    let wrong = |words: &str| Some(words.to_owned());
    assert_eq!(
        said,
        [
            None,
            wrong("got 4, not 5 (test/main.ts:9)"),
            wrong("its rows: got \"cart.ts\", not \"b.ts\", at .rows[0].title (test/main.ts:12)"),
        ]
    );
}

#[test]
fn a_mistake_in_main_says_both_lines() {
    let it = a_panel("render: (thread) => {\n(thread as any).gone();\nreturn ui.text(\"\"); }");
    let why = once(&it, "\nawait render.panel({ thread: {} });").unwrap_err();
    assert!(why.ends_with("(main.ts:4, test/main.ts:4)"), "{why}");
}

#[test]
fn what_isnt_pretended_fails_the_test_also_if_the_code_catches_it() {
    let it = a_panel(
        "render: (thread) => thread.changes().then(() => ui.text(\"\"), () => ui.text(\"Fine\"))",
    );
    let lacks =
        "it asks for thread.changes(), and what's pretended has no changes (test/main.ts:3)";
    for body in [
        "await render.panel({ thread: {} });",
        "await assert.rejects(render.panel({ thread: {} }));",
        "await render.panel({ thread: {} }).catch(() => {});",
    ] {
        assert_eq!(once(&it, body), Err(lacks.to_owned()), "{body}");
    }
    let odd = once(
        &it,
        "await render.panel({ thread: { change: [] } } as any);",
    )
    .unwrap_err();
    assert!(odd.contains("unknown field `change`"), "{odd}");
    let odd = once(&it, "await render.panel({ project: {} } as any);");
    assert_eq!(
        odd,
        Err("render.panel needs a thread (test/main.ts:3)".to_owned())
    );
}

#[test]
fn a_test_waits_for_what_it_tries() {
    let it = a_panel(DRAWS);
    let why = once(&it, "render.panel({ thread: { changes: [] } });").unwrap_err();
    assert!(why.contains("put await before each"), "{why}");
    for body in [
        "assert.rejects(Promise.resolve(1));",
        "assert.rejects(render.panel({ thread: { changes: [] } }));",
        "const it = await render.panel({ thread: { changes: [] } }); it.open(\"cart.ts\");",
    ] {
        let why = once(&it, body).unwrap_err();
        assert!(why.contains("put await before each"), "{body}: {why}");
    }
    let why = once(&it, "await new Promise(() => {});").unwrap_err();
    assert_eq!(why, "It never finished.");
}

#[test]
fn a_test_reaches_nothing() {
    let it = a_panel(DRAWS);
    let gone = "assert.deepEqual([typeof fetch, typeof require, typeof process, typeof (globalThis as any).__ask], Array(4).fill(\"undefined\"));";
    assert_eq!(once(&it, gone), Ok(()));
    for from in ["node:fs", "../plugin.json", "../../other/tools.meh/main.ts"] {
        let test = format!("import it from \"{from}\";\nit;");
        let why = TestRunner::of(&it, &test).err().unwrap();
        assert!(why.contains(from), "{why}");
    }
    let main = Package {
        code: "import \"meh/test\";".into(),
        ..it
    };
    assert!(
        TestRunner::of(&main, "").is_err(),
        "nor does an extension reach its tests"
    );
}

#[test]
fn it_steps_through_what_was_drawn() {
    let it = a_panel(
        "async render(thread, at: any) {
  if (at?.typed) return ui.search({ label: \"Find\", typed: at.typed }, ui.text(`Found ${at.typed}`));
  if (at?.file) return ui.under(null, ui.text(`In ${at.file}`), { trail: [{ label: \"Start\", open: null }] });
  const rows = [\"a\", \"a\", \"b\"].map((title, id) => ({ title, open: title === \"b\" ? { file: \"b\" } : undefined, buttons: [ui.button(\"Delete\", \"deletes\", { about: id })] }));
  return ui.search({ label: \"Find\" }, ui.column(
    ui.pick(\"Days\", [{ label: \"A week\", value: { file: \"7\" } }]),
    ui.pick(\"Keep\", [{ label: \"A week\", value: 7 }], { does: \"keeps\", none: \"Off\", chosen: thread.saved as any }),
    ui.rows(rows),
    ui.buttons(ui.button(\"Rename\", \"renames\", { about: 1, ask: { label: \"Name\" } }), ui.link(\"More\", \"https://acme.dev\")),
  ));
},
actions: {
  deletes: (thread, id) => thread.send(`Delete ${id}`),
  keeps: (thread, its: any) => thread.save(its?.value),
  renames: (thread, its: any) => thread.start({ title: its.text, text: `${its.about}` }),
  empties: (thread) => thread.send(\" \"),
}",
    );
    let body = "const start = await render.panel({ thread: {} });
assert.equal((await start.open(\"b\")).text, \"Start\\nIn b\");
await assert.rejects((await start.open(\"b\")).back(), /the way back here is its trail: open\\(\"Start\"\\)/);
await assert.rejects(start.back(), /there's no way back here/);
assert.match(start.text, /^\\[Find\\]\\nDays: /);
assert.equal((await (await start.open(\"b\")).open(\"Start\")).text, start.text);
assert.equal((await start.pick(\"Days\", \"A week\")).text, \"Start\\nIn 7\");
assert.equal((await start.search(\" x \")).text, \"[Find: x]\\nFound x\");
const kept = await start.pick(\"Keep\", \"A week\");
assert.deepEqual(kept.effects.saved, [7]);
assert.match(kept.text, /Keep: A week/);
const off = await kept.pick(\"Keep\", \"Off\");
assert.deepEqual(off.effects.saved, [null]);
assert.match(off.text, /Keep: Off/);
assert.deepEqual((await start.row(\"a\", 1).click(\"Delete\")).effects.sent, [\"Delete 1\"]);
assert.equal(start.row(\"b\").text, \"- b\\n  [Delete]\");
const [started] = (await start.click(\"Rename\", { typed: \" new \" })).effects.started;
assert.deepEqual(started, { title: \"new\", text: \"1\" });
await assert.rejects(start.click(\"Delete\"), /3 buttons are called \"Delete\"/);
await assert.rejects(start.click(\"Rename\"), /asks for \"Name\"/);
await assert.rejects(start.click(\"More\"), /a link to https:\\/\\/acme.dev/);
await assert.rejects(start.click(\"Gone\"), /no button called \"Gone\", only/);
await assert.rejects(start.open(\"a\"), /2 rows are called \"a\"/);
await assert.rejects(async () => start.row(\"a\"), /2 rows are called \"a\": say which/);
await assert.rejects(start.row(\"a\", 0).open(\"a\"), /opens nothing/);";
    assert_eq!(once(&it, body), Ok(()));
}

fn an_account() -> Value {
    json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t", "client": "c", "hosts": {"acme.dev": "Bearer"}})
}

fn with_an_account() -> Package {
    let page = json!({"name": "Toy", "icon": "box", "of": "account"});
    let ours = json!({"account": an_account(), "page": page, "settings": {"writes": true, "exports": "sentry"}, "scopes": {}});
    let main = "const get = async (its: any, path: string) => its.get(`https://acme.dev/${path}`);
export default extension({
  page: { async render(its: any) {
    const first = await get(its, \"list\");
    const all = await Promise.all(first.map((name: string) => get(its, name)));
    return ui.text(all.join());
  } },
  settings: {
    render: async (its: any) => its.account.signed_in
      ? ui.column(ui.text(`${its.sends_to?.label ?? \"Nowhere\"}`), ui.buttons(ui.button(\"Make\", \"makes\", { ask: { label: \"Name\", initial: \"one\" } })))
      : ui.text(\"Sign in\"),
    actions: { async makes({ post, send_threads_to }: any, { text }: any) {
      const { id } = await post(\"https://acme.dev/new\", { name: text });
      await send_threads_to({ url: \"https://acme.dev/keys\", pointer: \"/0\", label: text, value: id });
    } },
  },
} as any);";
    toy(ours, main)
}

#[test]
fn a_service_answers_from_a_list_or_a_function_and_only_at_its_hosts() {
    let it = with_an_account();
    let body = "const list = { \"https://acme.dev/list\": { json: [\"a\", \"b\"] }, \"https://acme.dev/a\": { json: 1 }, \"https://acme.dev/b\": { json: 2 } };
const asked: string[] = [];
const answers = (url: string, { method, body, ...more }: any) => { assert.deepEqual([method, body, more], [\"GET\", undefined, {}]); asked.push(url); return list[url as keyof typeof list]; };
for (const either of [list, answers]) {
  const page = await render.page({ account: { responses: either } });
  assert.equal(page.text, \"1,2\");
  assert.deepEqual(page.requests, Object.keys(list));
}
assert.deepEqual(asked, Object.keys(list));
const refuses = () => ({ status: 403, json: \"never seen\" });
await assert.rejects(render.page({ account: { responses: refuses } }), /acme\\.dev answered 403/);";
    assert_eq!(once(&it, body), Ok(()));
    let missing = once(
        &it,
        "await render.page({ account: { responses: () => undefined } });",
    );
    assert!(
        missing
            .unwrap_err()
            .contains("get(\"https://acme.dev/list\")")
    );

    let settings = "const keys = { json: [\"https://key@o1.acme.dev/7\"] };
const start = await render.settings({ account: { responses: { \"https://acme.dev/new\": { status: 201, json: { id: 7 } }, \"https://acme.dev/keys\": keys } } });
assert.match(start.text, /Nowhere/);
const made = await start.click(\"Make\");
assert.deepEqual(made.effects.posted, [{ url: \"https://acme.dev/new\", body: { name: \"one\" } }]);
assert.equal(made.effects.sends_threads_to[0]!.value, 7);
assert.match(made.text, /one/);
assert.equal((await render.settings({ account: { signed_in: false } })).text, \"Sign in\");
const refuses = await render.settings({ account: { responses: () => ({ status: 409 }) } });
await assert.rejects(refuses.click(\"Make\", { typed: \"two\" }), { status: undefined, message: /answered 409/ });";
    assert_eq!(once(&it, settings), Ok(()));
    let apart = "const asked: unknown[] = [];
const answers = (url: string, { method, body }: any) => { asked.push([method, url, body]); return method === \"POST\" ? { json: { id: 7 } } : { json: [\"https://key@acme.dev/7\"] }; };
await (await render.settings({ account: { responses: answers } })).click(\"Make\");
assert.deepEqual(asked, [[\"POST\", \"https://acme.dev/new\", { name: \"one\" }], [\"GET\", \"https://acme.dev/keys\", undefined]]);
let times = 0;
const each = await render.page({ account: { responses: (url: string) => ({ json: url.endsWith(\"list\") ? [\"a\", \"a\"] : ++times }) } });
assert.equal(each.text, \"1,2\");
const both = { \"https://acme.dev/new\": { status: 409 }, \"POST https://acme.dev/new\": { json: { id: 8 } }, \"https://acme.dev/keys\": { json: [\"https://key@acme.dev/7\"] } };
const made = await (await render.settings({ account: { responses: both } })).click(\"Make\");
assert.equal(made.effects.sends_threads_to[0]!.value, 8);";
    assert_eq!(once(&it, apart), Ok(()));
}

#[test]
fn what_the_gateway_refuses_is_refused_when_pretended_too() {
    let it = with_an_account();
    let making = |keys: &str| {
        let body = format!(
            "const answers: any = {{ \"https://acme.dev/new\": {{ json: {{ id: 7 }} }}, {keys} }};
await (await render.settings({{ account: {{ responses: answers }} }})).click(\"Make\");"
        );
        once(&it, &body).unwrap_err()
    };
    for (keys, why) in [
        (
            "",
            "it asks for \"https://acme.dev/keys\", to send threads there",
        ),
        (
            "\"https://acme.dev/keys\": { status: 403 }",
            "acme.dev answered 403",
        ),
        (
            "\"https://acme.dev/keys\": { json: [] }",
            "acme.dev has no public DSN for one",
        ),
        (
            "\"https://acme.dev/keys\": { json: [\"https://key@acme.org/7\"] }",
            "its DSN is at acme.org, which isn't one of the hosts",
        ),
    ] {
        let said = making(keys);
        assert!(said.starts_with(why), "{keys}: {said}");
    }
    let too_large =
        "const answers = { \"https://acme.dev/list\": { json: \"a\".repeat(2 * 1024 * 1024) } };
await render.page({ account: { responses: answers } });";
    let said = once(&it, too_large).unwrap_err();
    assert!(
        said.starts_with("acme.dev answered with more than 2 MB"),
        "{said}"
    );
    let odd = with_an_account();
    let odd = Package {
        code: odd
            .code
            .replace("https://acme.dev/${path}", "${path}")
            .into(),
        ..odd
    };
    for (url, why) in [
        ("acme", "acme isn't an address"),
        (
            "https://me@acme.dev/list",
            "acme.dev isn't one of the hosts",
        ),
        (
            "https://acme.dev:444/list",
            "acme.dev isn't one of the hosts",
        ),
    ] {
        let main = Package {
            code: odd.code.replace("\"list\"", &format!("{url:?}")).into(),
            ..odd.clone()
        };
        let said = once(&main, "await render.page({ account: {} });").unwrap_err();
        assert!(said.starts_with(why), "{url}: {said}");
    }
    let keeps = a_panel(
        "render: () => ui.buttons(ui.button(\"Keep\", \"keeps\")),
actions: { async keeps(thread) { await thread.save_for_project(1); await thread.save_for_project(\"a\".repeat(1025)); } }",
    );
    let body = "await (await render.panel({ thread: {} })).click(\"Keep\");";
    let said = once(&keeps, body).unwrap_err();
    assert!(
        said.starts_with("that's more than an extension can keep for a project"),
        "{said}"
    );
}

#[test]
fn an_id_can_be_any_word_and_each_save_is_there() {
    let it = a_panel(
        "async render(thread, at: any) {
  const below = await thread.subthreads();
  if (at) return ui.text(`${at.id} of ${thread.id}`);
  const boxes = below.map(({ id, parent }) => ({ thread: id, below: parent }));
  const rows = below.map((it) => ({ title: it.title, open: { id: it.id }, detail: (thread.saved as any)?.last === it.id ? \"last\" : \"\" }));
  return ui.column(ui.graph(boxes), ui.rows(rows), ui.buttons(ui.button(\"Keep\", \"keeps\")));
},
actions: { async keeps(thread) { for (const { id } of await thread.subthreads()) await thread.save({ last: id }); } }",
    );
    let body = "const subthreads = [{ id: \"one\", title: \"One\", parent: \"me\", state: \"quiet\" as const }, { id: \"two\", title: \"Two\", parent: \"one\", state: \"quiet\" as const }];
const start = await render.panel({ thread: { id: \"me\", subthreads, saved: { last: \"one\" } } });
assert.deepEqual(start.data.children[0].boxes, [{ thread: \"one\", below: \"me\" }, { thread: \"two\", below: \"one\" }]);
assert.match(start.text, /thread two \\(below one\\)/);
assert.match(start.row(\"One\").text, /last/);
assert.equal((await start.open(\"Two\")).text, \"[Back]\\ntwo of me\");
assert.equal((await (await start.open(\"Two\")).back()).text, start.text);
const kept = await start.click(\"Keep\");
assert.deepEqual(kept.effects.saved, [{ last: \"one\" }, { last: \"two\" }]);
assert.match(kept.row(\"Two\").text, /last/);";
    assert_eq!(once(&it, body), Ok(()));
}

#[test]
fn a_worktree_without_files_and_a_folder_that_isnt_there_are_as_on_a_device() {
    let it = a_panel(
        "render: async (thread) => ui.text(JSON.stringify([await thread.list(), await thread.list(\"src\").catch((it) => it.message.split(\"\\n\")[0]), await thread.search(\"a\")]))",
    );
    let body = "const { text } = await render.panel({ thread: { files: {} } });
assert.equal(text, JSON.stringify([[], \"src isn't there\", []]));";
    assert_eq!(once(&it, body), Ok(()));
}

#[test]
fn two_boxes_with_one_title_say_what_to_do() {
    let it =
        a_panel("render: () => ui.graph([{ title: \"a\", open: 1 }, { title: \"a\", open: 2 }])");
    let why = once(
        &it,
        "await (await render.panel({ thread: {} })).open(\"a\");",
    )
    .unwrap_err();
    let says = "2 rows are called \"a\", so give each box a title of its own";
    assert!(why.starts_with(says), "{why}");
}

#[test]
fn asserting_means_what_it_does_in_node() {
    let it = a_panel(DRAWS);
    let cases = include_str!("asserts.mjs");
    let test = format!(
        "{cases}
for (const [name, run] of Object.entries(fine)) test(name, () => run(assert));
for (const [name, run] of Object.entries(wrong)) test(`wrong: ${{name}}`, () => run(assert));"
    );
    let odd = runs(&it, &test).into_iter();
    let odd = odd.filter(|ran| ran.failed.is_some() != ran.name.starts_with("wrong: "));
    assert_eq!(odd.collect::<Vec<_>>(), []);
    let body = "const fails = (run: () => void, says?: RegExp) => assert.rejects(async () => run(), says);
await fails(() => assert.equal(\"1\", 1), /got \"1\", not 1/);
await fails(() => assert.ok(\"\", \"none\"), /none: got \"\"/);
await fails(() => assert.deepEqual({ a: undefined }, {}), /at \\.a/);
await assert.rejects(assert.rejects(Promise.resolve(1)), /it worked/);
await assert.rejects(assert.rejects(Promise.reject(new Error(\"odd\")), RangeError), /failed with Error: odd/);
await assert.rejects(assert.rejects(Promise.reject(new Error(\"odd\")), {}), /fits any error/);
await assert.rejects(async () => assert.ok(false, new RangeError(\"mine\")), RangeError);";
    assert_eq!(once(&it, body), Ok(()));
}

#[test]
fn an_endless_loop_ends_at_its_time_also_in_the_interpreter_of_a_mac() {
    let within = Duration::from_millis(300);
    let too_long = Some("It took too long, so meh stopped it.".to_owned());
    let endless = WasmSandbox::with_only_its_time("for (;;);", within);
    assert_eq!(endless.err(), too_long);
    #[cfg(has_the_older_engine)]
    assert_eq!(
        WasmSandbox::in_the_interpreter("for (;;);", within).err(),
        too_long
    );
}

#[test]
fn a_test_that_never_ends_or_eats_memory_is_stopped_and_the_rest_still_run() {
    let test = "test(\"endless\", () => { for (;;); });
test(\"too much\", () => { const all = []; for (;;) all.push(new ArrayBuffer(1 << 20)); });
test(\"the panel\", async () => { await render.panel({ thread: { title: \"loops\" } }); });
test(\"fine\", () => {});";
    let it = a_panel(
        "render: (thread) => { while (thread.title === \"loops\"); return ui.text(\"\"); }",
    );
    let said: Vec<_> = runs(&it, test).into_iter().map(|ran| ran.failed).collect();
    let too_long = "It took too long, so meh stopped it.";
    assert_eq!(said[0].as_deref(), Some(too_long));
    assert!(said[1].as_ref().unwrap().contains("memory"), "{said:?}");
    let in_the_panel = "It took too long, so meh stopped it (test/main.ts:4)";
    assert_eq!(said[2].as_deref(), Some(in_the_panel));
    assert_eq!(said[3], None);
}

#[test]
fn only_the_interpreter_of_a_mac_gets_a_longer_clock() {
    let longest = |os| crate::config::config_for(os).1.as_secs();
    assert_eq!(["linux", "windows", "macos"].map(longest), [10, 10, 30]);
}

#[test]
fn all_tests_share_one_budget() {
    let it = a_panel(DRAWS);
    let test = "import { test } from \"meh/test\";
test(\"never ends\", () => { for (;;); });
test(\"is fine\", () => {});";
    let runner = TestRunner::within(
        Budget::new(DEFAULT_FUEL, *MAX_TEST_DURATION),
        &it,
        Some(test),
    )
    .unwrap();
    let all = runner.tests().unwrap().into_iter().map(|ran| ran.failed);
    let all: Vec<_> = all.map(Option::unwrap).collect();
    assert!(all[0].starts_with("It took too long"), "{all:?}");
    assert!(all[1].starts_with("It wasn't run"), "{all:?}");
    let late = TestRunner::within(Budget::new(DEFAULT_FUEL, Duration::ZERO), &it, Some(test));
    assert_eq!(late.err().unwrap(), "It took too long, so meh stopped it.");
}

fn reported(package: &Package, test: Option<&str>) -> Vec<(String, bool, String)> {
    let all = report::checks(package, Ok(test.map(str::to_owned)));
    let all = all.report.into_iter();
    all.map(|its| (its.what, its.is_fine, its.says)).collect()
}

fn fine(what: &str, says: &str) -> (String, bool, String) {
    (what.to_owned(), true, says.to_owned())
}

fn wrong(what: &str, says: &str) -> (String, bool, String) {
    (what.to_owned(), false, says.to_owned())
}

fn of_a_service(settings: &str) -> Package {
    let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
        "client": "1", "hosts": {"acme.dev": "Bearer"}});
    let ours = json!({"name": "Toy", "panel": {}, "settings": {}, "account": account});
    let main = format!(
        "export default extension({{
  panel: {{ {DRAWS} }},
  settings: {{ async render(its) {{
{settings}
  }} }},
}});"
    );
    toy(ours, &main)
}

#[test]
fn a_report_has_each_part_and_no_mistake_hides_another() {
    let careful = of_a_service(
        "if (!its.account.signed_in) return ui.quiet(\"Sign in\");
    const all: any = await its.get(\"https://acme.dev/all\").catch(() => []);
    return ui.text(`${all.length} projects`);",
    );
    let test = "import { assert, render, test } from \"meh/test\";
const account = { responses: { \"https://acme.dev/all\": { json: [1, 2] } } };
export const samples = { panel: { thread: { changes: [] } }, settings: { account } };
test(\"it counts\", async () => assert.equal((await render.settings({ account })).text, \"2 projects\"));";
    assert_eq!(
        reported(&careful, Some(test)),
        [
            fine("Its panel, with its sample", ""),
            fine("Its settings, with its sample", "2 projects"),
            fine("Odd situations", "Fine in all 7."),
            fine("Its tests", "It passed."),
        ]
    );
    let careless = of_a_service(
        "const all: any = await its.get(\"https://acme.dev/all\");
    return ui.text(`${all.map((it: any) => it).length} projects`);",
    );
    let test = test.replace("\"2 projects\"", "\"3 projects\"");
    let says = "3 of 7 failed
- settings signed out: sign in first
- settings when the service refuses: acme.dev answered 403
- settings when the service answers {}: not a function (main.ts:6)";
    assert_eq!(
        reported(&careless, Some(&test)),
        [
            fine("Its panel, with its sample", ""),
            fine("Its settings, with its sample", "2 projects"),
            wrong("Odd situations", says),
            wrong(
                "Its tests",
                "1 of 1 failed\n- it counts: got \"2 projects\", not \"3 projects\" (test/main.ts:4)"
            ),
        ]
    );
}

#[test]
fn a_report_without_tests_or_samples_says_so() {
    let it = of_a_service("return ui.text(its.account.signed_in ? \"In\" : \"Out\");");
    let why = "It isn't beside this thread, so draw it here: give it a sample in test/main.ts, as samples.settings.";
    let lacks = wrong("Its settings, with its sample", why);
    let is_fine = fine("Odd situations", "Fine in all 7.");
    let none = fine("Its tests", "There are none. Write them in test/main.ts.");
    let all = [lacks.clone(), is_fine.clone(), none];
    assert_eq!(reported(&it, None), all);
    let broken = "import { test } from \"meh/test\";\nconst a = ;";
    let all = [
        lacks,
        is_fine,
        wrong("Its tests", "Expression expected (test/main.ts:2)"),
    ];
    assert_eq!(reported(&it, Some(broken)), all);
}

#[test]
fn a_mistake_in_a_sample_says_which_one() {
    for (sample, why) in [
        ("{ thread: { titel: \"Cart\" } }", "unknown field `titel`"),
        ("{ thread: {}, tread: {} }", "unknown field `tread`"),
        (
            "{ thread: {}, project: {} }",
            "only one of thread, project, account and artifact",
        ),
        ("{ project: {} }", "needs a thread"),
    ] {
        let test = format!("export const samples = {{ panel: {sample} }};");
        let said = reported(&a_panel(DRAWS), Some(&test));
        let (_, is_fine, says) = &said[0];
        let is_said = says.starts_with("samples.panel in test/main.ts: ") && says.contains(why);
        assert!(!is_fine && is_said, "{says}");
        assert_eq!(
            said[1],
            fine("Odd situations", "Fine in all 4."),
            "it's said once"
        );
    }
}

#[test]
fn a_part_that_is_missing_or_a_glance_that_throws_hides_nothing_else() {
    let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
        "client": "1", "hosts": {"acme.dev": "Bearer"}});
    let ours =
        json!({"name": "Toy", "panel": {}, "settings": {}, "account": account, "scopes": {}});
    let main = "export default extension({ panel: {
  glance: () => { throw new Error(\"no glance\"); },
  render: (thread) => { if (thread.is_chat) throw new Error(\"no chat\"); return ui.text(\"Fine\"); },
} });";
    let test = "import { assert, render, test } from \"meh/test\";
test(\"it draws\", async () => assert.equal((await render.panel({ thread: {} })).text, \"Good\"));";
    let said = reported(&toy(ours, main), Some(test));
    let says: Vec<_> = said
        .iter()
        .map(|(what, is_fine, says)| (&**what, *is_fine, &**says))
        .collect();
    assert_eq!(says.len(), 3, "{says:?}");
    assert!(
        !says[0].1 && says[0].0.contains("settings") && says[0].2.contains("settings"),
        "{says:?}"
    );
    let odd = "1 of 1 failed\n- panel in a chat, without a repository, a pull request or changes: glance: no glance (main.ts:3); panel: no chat (main.ts:4)";
    assert_eq!(says[1], ("Odd situations", false, odd));
    assert!(says[2].2.contains("got \"Fine\", not \"Good\""), "{says:?}");
}

#[test]
fn a_file_that_isnt_as_usual_is_tried_only_if_it_reads_any() {
    let reads = "render: async (thread) => { const its = await thread.read(\"a.json\"); return ui.text(JSON.parse((its as any).text).a); }";
    let said = |it: &Package| reported(it, None).remove(0);
    let why = "4 of 4 failed
- panel in a chat, without a repository, a pull request or changes: a.json isn't there
- panel when no file is there: a.json isn't there
- panel when each file is too big: unexpected token: 'undefined' (main.ts:3)
";
    let (_, is_fine, says) = said(&a_panel(reads));
    assert!(!is_fine && says.starts_with(why), "{says}");
    let main = format!("export default extension({{ panel: {{ {DRAWS} }} }});");
    let it = toy(
        json!({"panel": named(), "scopes": {"changes": true}}),
        &main,
    );
    assert_eq!(said(&it), fine("Odd situations", "Fine in the only one."));
}

#[test]
fn a_kit_that_cant_load_says_why_instead_of_nothing() {
    let of = |it: &Package, budget: Budget| {
        let all = report::reports(it, (None, None), Arc::new(budget));
        let all = all.report.into_iter();
        all.map(|its| (its.what, its.is_fine, its.says))
            .collect::<Vec<_>>()
    };
    let time = Duration::from_secs(60);
    for budget in [
        Budget::new(1000, time),
        Budget::new(ALL_WORK, Duration::ZERO),
    ] {
        let said = of(&a_panel(DRAWS), budget);
        let [(what, false, says)] = &said[..] else {
            panic!("{said:?}")
        };
        assert!(what == "Its tests" && says.contains("too long"), "{says}");
    }
    let main = "throw new Error(\"no\");\nexport default extension({});";
    let broken = toy(json!({"panel": named()}), main);
    assert_eq!(
        of(&broken, Budget::new(ALL_WORK, time)),
        [],
        "the trial beside it says so"
    );
}

#[test]
fn samples_that_arent_any_leave_the_tests_running() {
    let test = "import { assert, test } from \"meh/test\";
export const samples = 5;
test(\"one\", () => assert.equal(1, 1));";
    let said = reported(&a_panel(DRAWS), Some(test));
    let why = "samples has to be an object (test/main.ts)";
    assert_eq!(said[0], wrong("Samples", why));
    assert_eq!(said[1], fine("Odd situations", "Fine in all 4."));
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[2].0 == "Its tests" && said[2].1, "{said:?}");
}

#[test]
fn a_sample_in_html_has_its_mock_activity_whole() {
    let folder = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("examples/progress");
    let package = crate::api::package(&folder);
    let test = std::fs::read_to_string(folder.join(TEST)).unwrap();
    let pages = |test: &str| {
        let report::Checked { report, pages } = report::checks(&package, Ok(Some(test.to_owned())));
        (report[0].clone(), pages)
    };
    let (drew, all) = pages(&test);
    assert!(
        drew.is_fine && drew.says.contains("Cart page: working"),
        "{drew:?}"
    );
    let [page] = &all[..] else { panic!("{all:?}") };
    assert_eq!(
        (&*page.place, &page.clicks[..]),
        (
            "panel",
            &["Cart page", "Only what's working"].map(str::to_owned)[..]
        )
    );
    assert!(!page.code.contains("import type"), "{}", page.code);
    let items = &page.threads.as_ref().unwrap()["items"];
    let cart = "00000000020000000000000002";
    assert_eq!(
        (&items[0]["thread"], &items[0]["title"]),
        (&json!(cart), &json!("Cart page"))
    );
    assert_eq!(
        (&items[0]["state"], &items[0]["intervals"]),
        (&json!("working"), &json!([]))
    );
    assert_eq!(
        (&items[1]["title"], &items[1]["groups"]),
        (&json!("Docs"), &json!([]))
    );
    assert_eq!(page.details[cart]["groups"][0]["title"], "Lay it out");
    let odd = test.replace(
        "title: \"Lay it out\", state: \"running\"",
        "title: \"Lay it out\", state: \"odd\"",
    );
    let (drew, none) = pages(&odd);
    assert!(!drew.is_fine && none.is_empty());
    assert!(
        drew.says
            .starts_with("samples.panel.activity in test/main.ts: unknown variant `odd`"),
        "{}",
        drew.says
    );
}

#[test]
fn cache_tests_support_shared_cache_ttl_prefix_clear_mixed_promises_and_guards() {
    let account = json!({
        "authorize": "https://acme.dev/authorize",
        "token": "https://acme.dev/token",
        "client": "c1",
        "hosts": {"acme.dev": "Bearer"},
    });
    let main = r#"import { extension, ui, type AccountPage } from "meh";
export default extension<AccountPage>({
  page: {
    async render({ account, get, cache }, at) {
      if (!account.signed_in) {
        if (at === "try_cache") await cache.get("items");
        return ui.nothing("Sign in", "Sign in first.");
      }
      if (at === "bad_value") {
        await cache.set("bad", undefined as never);
      }
      if (at === "nan") {
        await cache.set("bad", { x: NaN });
      }
      if (at === "mixed") {
        const [remote, local] = await Promise.all([
          get<{ label: string }>("https://acme.dev/item"),
          cache.get<{ id: number; name: string }[]>("items"),
        ]);
        return ui.text(`${remote.label}:${(local ?? []).map((r) => r.name).join(",")}`);
      }
      if (at && typeof at === "object" && "detail" in at) {
        const items = (await cache.get<{ id: number; name: string; tag: string }[]>("items")) ?? [];
        const row = items.find((r) => r.id === at.detail);
        return ui.text(`detail:${row?.name}:${row?.tag}`);
      }
      let rows = await cache.get<{ id: number; name: string; tag: string }[]>("items");
      if (!rows) {
        let fetched: unknown;
        try {
          fetched = await get("https://acme.dev/items");
        } catch {
          return ui.nothing("Couldn't load", "Try again later.");
        }
        if (!Array.isArray(fetched)) {
          return ui.nothing("Nothing here", "No items returned.");
        }
        rows = fetched.map((item: { id: number; name: string }) => ({
          id: item.id,
          name: item.name,
          tag: "cached",
        }));
        await cache.set("items", rows, { ttl_ms: 60_000 });
      }
      return ui.rows(rows.map((r) => ({ title: r.name, open: { detail: r.id } })));
    },
  },
});"#;
    let manifest = json!({
        "name": "cached",
        "description": "Cached items",
        "extensions": {"tools.meh": {
            "api": API,
            "name": "Cached",
            "page": {"name": "Cached", "icon": "box", "of": "account"},
            "account": account,
        }}
    });
    let package = Package::new(manifest.to_string(), main);

    let test_code = r#"import { assert, cache, render, test, type MockAccount, type Samples } from "meh/test";

export const samples: Samples = {
  page: {
    account: {
      signed_in: true,
      responses: {
        "https://acme.dev/items": { json: [{ id: 1, name: "Alpha" }] },
      },
    },
  },
};

test("shared cache persists across renders and open", async () => {
  const handle = await cache.open();
  const account: MockAccount = {
    signed_in: true,
    responses: {
      "https://acme.dev/items": { json: [{ id: 1, name: "Alpha" }, { id: 2, name: "Beta" }] },
    },
  };
  const first = await render.page({ account, cache: handle });
  assert.equal(first.requests.length, 1);
  assert.match(first.text, /Alpha/);

  const second = await render.page({ account, cache: handle });
  assert.equal(second.requests.length, 0);
  assert.match(second.text, /Beta/);

  const opened = await second.open("Alpha");
  assert.equal(opened.requests.length, 0);
  assert.match(opened.text, /detail:Alpha:cached/);
});

test("cache distinguishes null from miss and supports delete and clear(prefix)", async () => {
  const handle = await cache.open();
  assert.equal(await handle.get("missing"), undefined);
  await handle.set("null_val", null);
  assert.equal(await handle.get("null_val"), null);
  await handle.set("ov:a", 1);
  await handle.set("ov:b", 2);
  await handle.set("dt:a", 3);
  await handle.clear("ov:");
  assert.equal(await handle.get("ov:a"), undefined);
  assert.equal(await handle.get("ov:b"), undefined);
  assert.equal(await handle.get("dt:a"), 3);
  await handle.delete("dt:a");
  assert.equal(await handle.get("dt:a"), undefined);
});

test("mixed Promise.all([get, cache.get]) preserves order and budgets", async () => {
  const handle = await cache.open();
  await handle.set("items", [{ id: 1, name: "Local", tag: "ok" }]);
  const account: MockAccount = {
    signed_in: true,
    responses: {
      "https://acme.dev/item": { json: { label: "Remote" } },
    },
  };
  const page = await render.page({ account, cache: handle, at: "mixed" });
  assert.equal(page.requests.length, 1);
  assert.match(page.text, /Remote:Local/);
});

test("signed-out cache access and invalid values are rejected", async () => {
  const handle = await cache.open();
  await assert.rejects(
    render.page({ account: { signed_in: false }, cache: handle, at: "try_cache" }),
    /sign in first/,
  );
  await assert.rejects(
    render.page({ account: { signed_in: true }, cache: handle, at: "bad_value" }),
    /JSON/,
  );
  await assert.rejects(
    render.page({ account: { signed_in: true }, cache: handle, at: "nan" }),
    /finite/,
  );
  await handle.set("proto", JSON.parse('{"__proto__":{"a":1},"ok":true}'));
  const protoBack = await handle.get<Record<string, unknown>>("proto");
  assert.equal(Object.prototype.hasOwnProperty.call(protoBack, "__proto__"), true);
  assert.deepEqual(protoBack?.["__proto__"], { a: 1 });
  await handle.set("date", { when: new Date("2026-01-01T00:00:00.000Z") } as any);
  assert.deepEqual(await handle.get("date"), { when: "2026-01-01T00:00:00.000Z" });
  const sparse: unknown[] = [];
  sparse[2] = 3;
  await assert.rejects(handle.set("sparse", sparse as any), /JSON/);
});

test("add only stores a value where there is none", async () => {
  const handle = await cache.open();
  assert.equal(await handle.add("k", 1, { ttl_ms: 60_000 }), true);
  assert.equal(await handle.add("k", 2), false);
  assert.equal(await handle.get("k"), 1);
  await handle.delete("k");
  assert.equal(await handle.add("k", 2), true);
});

test("handles are auto-disposed between tests", async () => {
  for (let i = 0; i < 16; i += 1) {
    await cache.open();
  }
  await assert.rejects(cache.open(), /at most 16/);
});

test("second test gets a fresh handle quota", async () => {
  const handle = await cache.open();
  assert.equal(await handle.get("anything"), undefined);
});
"#;

    let report::Checked { report, .. } = report::checks(&package, Ok(Some(test_code.to_owned())));
    for item in &report {
        assert!(item.is_fine, "{item:?}");
    }

    let unawaited = r#"import { cache, test } from "meh/test";
test("forgot await", async () => {
  const handle = await cache.open();
  handle.set("k", 1);
});"#;
    let failed = TestRunner::of(&package, unawaited)
        .unwrap()
        .tests()
        .unwrap();
    assert!(
        failed[0]
            .failed
            .as_deref()
            .is_some_and(|why| why.contains("put await before each")),
        "{failed:?}"
    );
}

#[test]
fn meh_test_runs_named_pages_and_samples_pages() {
    let manifest = json!({
        "name": "multi",
        "description": "Multi-page extension",
        "extensions": {"tools.meh": {
            "api": 19,
            "name": "Multi",
            "icon": "box",
            "account": {
                "authorize": "https://acme.dev/a",
                "token": "https://acme.dev/t",
                "client": "1",
                "hosts": {"acme.dev": "Bearer"},
            },
            "page": {"name": "Overview", "of": "account"},
            "pages": {
                "traces": {"name": "Traces", "of": "account"},
                "board": {"name": "Board", "of": "project"},
            },
        }}
    })
    .to_string();
    let main = r#"import { extension, ui, type AccountPage, type Project } from "meh";
export default extension<AccountPage | Project>({
  page: {
    render(its: AccountPage, at) {
      return ui.text(`overview:${its.account.signed_in}:${at ?? "root"}`);
    },
  },
  pages: {
    traces: {
      async render(its: AccountPage, at) {
        if (!its.account.signed_in) return ui.nothing("Sign in", "Sign in first");
        if (at === "detail") return ui.under(null, ui.text("trace-detail"));
        return ui.rows([{ title: "GET /checkout", open: "detail" }]);
      },
    },
    board: {
      render(project: Project) {
        return ui.text(`board:${project.name}`);
      },
    },
  },
});"#;
    let test_code = r#"import { assert, render, test, type Samples } from "meh/test";

export const samples: Samples = {
  page: { account: { signed_in: true } },
  pages: {
    traces: { account: { signed_in: true } },
    board: { project: { name: "shop" } },
  },
};

test("renders default and named pages", async () => {
  const overview = await render.page({ account: { signed_in: true } });
  assert.match(overview.text, /overview:true:root/);

  const traces = await render.page({ account: { signed_in: true }, page: "traces" });
  assert.match(traces.text, /GET \/checkout/);
  const detail = await traces.open("GET /checkout");
  assert.match(detail.text, /trace-detail/);

  const board = await render.page({ project: { name: "shop" }, page: "board" });
  assert.match(board.text, /board:shop/);
});
"#;
    let package = Package::new(manifest, main);
    let report::Checked { report, .. } = report::checks(&package, Ok(Some(test_code.to_owned())));
    for item in &report {
        assert!(item.is_fine, "{item:?}");
    }
    assert!(
        report
            .iter()
            .any(|item| item.what == "Its traces page, with its sample"),
        "{report:?}"
    );
    assert!(
        report
            .iter()
            .any(|item| item.what == "Its board page, with its sample"),
        "{report:?}"
    );
}

#[test]
fn render_page_passes_reload_option_in_meh_test() {
    let manifest = json!({
        "name": "reloader",
        "description": "Reloader",
        "extensions": {"tools.meh": {
            "api": 20,
            "name": "Reloader",
            "icon": "box",
            "page": {"name": "Board", "of": "project"},
        }}
    })
    .to_string();
    let main = r#"import { extension, ui } from "meh";
export default extension({
  page: {
    render(project, _at, options) {
      return ui.updated(1700000000000, ui.text(`${project.name}:${Boolean(options?.reload)}`));
    },
  },
});"#;
    let test_code = r#"import { assert, render, test } from "meh/test";
test("passes reload flag to page.render", async () => {
  const normal = await render.page({ project: { name: "shop" } });
  assert.equal(normal.text, "shop:false");
  assert.equal(normal.data.updated_ms, 1700000000000);
  const forced = await render.page({ project: { name: "shop" }, reload: true });
  assert.equal(forced.text, "shop:true");
});"#;
    let runner = TestRunner::of(&Package::new(manifest, main), test_code).unwrap();
    let ran = runner.tests().unwrap();
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].failed, None, "{ran:?}");
}

#[test]
fn rendered_row_preserves_total_ms_in_meh_test() {
    let manifest = json!({
        "name": "waterfall",
        "description": "Waterfall",
        "extensions": {"tools.meh": {
            "api": 20,
            "name": "Waterfall",
            "icon": "box",
            "page": {"name": "Traces", "of": "project"},
        }}
    })
    .to_string();
    let main = r#"import { extension, ui } from "meh";
export default extension({
  page: {
    render(_project, at) {
      if (at) return ui.text(`opened:${JSON.stringify(at)}`);
      return ui.column(
        ui.rows([
          { title: "one", timing: { start_ms: 0, duration_ms: 50 }, open: { span: 1 } },
          { title: "two", timing: { start_ms: 50, duration_ms: 150 }, open: { span: 2 } },
        ], { total_ms: 250 }),
        ui.rows([{ title: "plain" }]),
      );
    },
  },
});"#;
    let test_code = r#"import { assert, render, test } from "meh/test";
test("row() preserves total_ms for timed rows and omits it for untimed rows", async () => {
  const page = await render.page({ project: { name: "shop" } });
  const two = page.row("two");
  assert.equal(two.data.total_ms, 250);
  assert.deepEqual(two.data.rows[0].timing, { start_ms: 50, duration_ms: 150 });
  const opened = await two.open("two");
  assert.equal(opened.text, '[Back]\nopened:{"span":2}');
  const plain = page.row("plain");
  assert.equal("total_ms" in plain.data, false);
});"#;
    let runner = TestRunner::of(&Package::new(manifest, main), test_code).unwrap();
    let ran = runner.tests().unwrap();
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].failed, None, "{ran:?}");
}
