import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';

const root = resolve(import.meta.dirname, '..');
const astGrep = join(root, 'web/conversation/node_modules/.bin/ast-grep');
const GATEWAY = 'crates/meh-gateway/src';
const MEHD = 'crates/mehd/src';

function refused(file, code, base = GATEWAY) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-rules-'));
  try {
    for (const its of ['rules', 'sgconfig.yml']) cpSync(join(root, its), join(folder, its), { recursive: true });
    const path = join(folder, base, file);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, code);
    const { stdout, stderr } = spawnSync(astGrep, ['scan', '--json=compact'], { cwd: folder, encoding: 'utf8' });
    assert.ok(stdout, stderr);
    return [...new Set(JSON.parse(stdout).map(({ ruleId }) => ruleId))];
  } finally {
    rmSync(folder, { recursive: true });
  }
}

const each = (files, expected, base = GATEWAY) => {
  for (const [file, code] of files) assert.deepEqual(refused(file, code, base), expected, `${file}: ${code}`);
};

const COMPONENT = 'components/agents.rs';
const DEEPER = 'components/agents/store.rs';

test('a component never uses another one, or what is above it', () => {
  each(
    [
      [COMPONENT, 'use crate::components::skills;'],
      [COMPONENT, 'use crate::{Result, components::skills::State};'],
      [COMPONENT, 'use crate::{Step, components::{skills}, now_ms};'],
      [COMPONENT, 'fn a(step: &mut Step) { crate::components::skills::add(step) }'],
      [COMPONENT, 'fn a(state: &crate::components::skills::State) {}'],
      [COMPONENT, 'use crate::workflows::removal;'],
      [COMPONENT, 'use crate::{Components};'],
      [COMPONENT, 'use crate::{Core, Step};'],
      [DEEPER, 'use crate::components::skills;'],
      ['components.rs', 'use crate::workflows::removal;'],
    ],
    ['gateway-components-stay-apart'],
  );
});

test('shared never uses a component, and the base uses neither', () => {
  each(
    [
      ['shared/access.rs', 'use crate::components::agents;'],
      ['shared/access.rs', 'use crate::workflows::reconcile;'],
    ],
    ['gateway-components-stay-apart'],
  );
  each(
    [
      ['base/subscriptions.rs', 'use crate::components::agents;'],
      ['base/subscriptions.rs', 'use crate::{Result, workflows::reconcile};'],
      ['base/subscriptions.rs', 'use crate::Core;'],
    ],
    ['gateway-components-stay-apart'],
  );
  each(
    [
      ['base/subscriptions.rs', 'use crate::shared::Access;'],
      ['base/subscriptions.rs', 'use crate::{Result, shared::Access};'],
      ['base/subscriptions.rs', 'fn a(step: &crate::Step) {}'],
      ['base.rs', 'use crate::Gateway;'],
    ],
    ['gateway-base-uses-nothing-above'],
  );
});

test('nothing in the folders uses what is beside them', () => {
  each(
    [
      [COMPONENT, 'use crate::links::Link;'],
      [COMPONENT, 'use crate::{Result, links::{Link}};'],
      [COMPONENT, 'use crate::{links};'],
      [COMPONENT, 'fn a() { crate::links::Link() }'],
      [COMPONENT, 'fn a(store: &crate::Store) {}'],
      [COMPONENT, 'use crate::*;'],
      [COMPONENT, 'use crate as all;'],
      [COMPONENT, 'use crate::{self as all};'],
      ['base/db.rs', 'use crate::store::Store;'],
      ['shared/access.rs', 'use crate::{base::Subscriptions, transfer::OutgoingTransfer};'],
      ['workflows/reports.rs', 'use crate::{Core, links::Link};'],
    ],
    ['gateway-folders-use-nothing-beside-them'],
  );
});

test('only what has to do with the whole gateway is beside the folders', () => {
  const files = readdirSync(join(root, GATEWAY)).filter((name) => name.endsWith('.rs'));
  const folders = ['base.rs', 'components.rs', 'lib.rs', 'shared.rs', 'workflows.rs'];
  const beside = files.filter((name) => !folders.includes(name)).sort();
  assert.deepEqual(beside, ['http.rs', 'links.rs', 'save.rs', 'store.rs', 'test_harness.rs', 'transfer.rs']);
});

test('a path cannot lead out of a folder unseen', () => {
  each(
    [
      [DEEPER, 'use super::super::skills;'],
      [DEEPER, 'use super::{Said, super::skills};'],
      [DEEPER, 'fn a() { self::super::super::skills::add() }'],
      ['base/subscriptions.rs', 'use super::super::links;'],
      ['workflows/start.rs', 'use super::super::links;'],
      ['transfer.rs', 'use super::super::worker::Worker;'],
    ],
    ['gateway-paths-say-where-they-lead'],
  );
  each(
    [
      ['components/agents/store/deep.rs', 'use super::super::super::skills;'],
      ['base/db/deep.rs', 'use super::super::super::links;'],
      ['transfer/send.rs', 'use super::super::super::worker::Worker;'],
    ],
    ['gateway-paths-say-where-they-lead-from-deeper'],
  );
  each(
    [
      [COMPONENT, 'use super::skills;'],
      [COMPONENT, 'use super::{skills};'],
      [COMPONENT, 'fn a() { super::skills::add() }'],
      [COMPONENT, 'fn a() { assert!(super::skills::is_on()) }'],
      ['workflows.rs', 'use super::credential_leases;'],
      ['lib.rs', 'use super::worker::Worker;'],
    ],
    ['gateway-component-doesnt-look-beside-itself'],
  );
});

test('a component starts nothing by itself', () => {
  each(
    [
      [COMPONENT, 'fn a() { tokio::spawn(look()); }'],
      [COMPONENT, 'use tokio::spawn; fn a() { spawn(look()); }'],
      [DEEPER, 'async fn a() { loop { tokio::time::sleep(EVERY).await; } }'],
      [DEEPER, 'fn a() { let every = tokio::time::interval(EVERY); }'],
    ],
    ['gateway-work-in-one-place'],
  );
  each(
    [
      [COMPONENT, 'fn a(view: &mut View) { view.work(|work| work.want(job, look)); }'],
      [COMPONENT, 'fn a(asking: &mut JoinSet<()>) { asking.spawn(ask()); }'],
      [COMPONENT, 'mod tests { fn a() { tokio::spawn(look()); } }'],
      ['workflows/scheduler.rs', 'fn a() { tokio::spawn(run()); }'],
    ],
    [],
  );
});

test('the folders change things only in a save', () => {
  each(
    [
      [COMPONENT, 'fn a(subscriptions: &mut Subscriptions) { subscriptions.index_mut().models.clear() }'],
      ['workflows/start.rs', 'fn a(core: &mut Core) { core.index.index_mut().models.clear() }'],
      ['base/work.rs', 'fn a(subscriptions: &mut Subscriptions) { Subscriptions::index_mut(subscriptions).models.clear() }'],
      ['shared/access.rs', 'fn a(gateway: &Gateway) { gateway.core().index.models.len() }'],
      [COMPONENT, 'fn a(gateway: &Gateway, op: Op) { gateway.set(op) }'],
      ['workflows/start.rs', 'fn a(core: &mut Core, news: News) { core.index.publish(news) }'],
      ['workflows/start.rs', 'fn a(core: &mut Core) { core.store.put_quota() }'],
      ['workflows/start.rs', 'fn a(core: &mut Core, next: Shared) { core.shared = next }'],
      [COMPONENT, 'fn a(gateway: &Gateway) { gateway.with(|core| core.index.threads.len()) }'],
      [COMPONENT, 'fn a(gateway: &Gateway) { gateway.with(|it| it.index.threads.len()) }'],
      [COMPONENT, 'fn a(gateway: &Gateway) { gateway.relay_within(worker, None, what, LIMIT) }'],
      [COMPONENT, 'fn a(gateway: &Gateway) { gateway.clone().relay_within(worker, None, what, LIMIT) }'],
      [COMPONENT, 'fn a(gateway: &Gateway) { gateway.with(|core| { let it = gateway.with(|core| core.view()); }) }'],
    ],
    ['gateway-changes-only-in-a-save'],
  );
  each(
    [[COMPONENT, 'fn a(gateway: &Gateway) { gateway.with(|core| core.save(While::ItMoves, Keep::Soon, add)) }']],
    ['gateway-asks-whether-it-still-is'],
  );
  each([[COMPONENT, 'fn a(step: &Step) { step.parts() }']], ['gateway-parts-are-for-workflows']);
  each(
    [
      [COMPONENT, 'impl Gateway { pub fn add(&self) {} }'],
      [COMPONENT, 'impl Adds for crate::Step<\'_> {}'],
      ['workflows/start.rs', 'impl Core { pub fn start(&self) {} }'],
    ],
    ['gateway-has-no-methods-from-its-parts'],
  );
});

test('a path of the API is written beside its request, not where it is asked or answered', () => {
  each(
    [
      ['http.rs', 'fn a(client: &Client) { client.get("/v2/usage") }'],
      ['http.rs', 'fn a() -> String { format!("/v2/threads/{thread}/title") }'],
    ],
    ['requests-are-types'],
  );
  each([['http.rs', 'fn a(client: &Client) { client.get("https://mcp.example.com/v2/mcp") }']], []);
});

test('a macro hides nothing', () => {
  each(
    [
      [COMPONENT, 'fn a() { tracing::info!("{}", crate::usage::total()) }'],
      ['workflows/start.rs', 'fn a() { vec![(crate::links::Link(),)] }'],
      ['workflows/start.rs', 'fn a(core: &mut Core) { matches!(core.index.index_mut(), _) }'],
    ],
    ['gateway-isnt-hidden-in-a-macro'],
  );
});

test('what goes down, and tests, are left alone', () => {
  each(
    [
      [COMPONENT, 'mod store; use crate::{Result, Step, View, base::Tx, shared::Access}; pub(super) struct State;'],
      [COMPONENT, '#[cfg(test)] mod tests { use super::*; use crate::{test_harness::Bench, components::skills}; }'],
      ['components/agents/tests.rs', 'use super::*; use crate::{test_harness::Bench, workflows::removal};'],
      [DEEPER, 'use super::{Said, SaidBy}; use crate::base::Tx;'],
      ['base/subscriptions.rs', 'use super::db; impl Subscriptions { pub fn index_mut(&mut self) {} }'],
      ['shared/access.rs', 'use super::settings; use crate::{Gateway, shared::devices};'],
      ['workflows/start.rs', 'use crate::{Components, Core, components::agents}; fn a(step: &Step) { step.parts() }'],
      [COMPONENT, 'fn a(path: &Path, asked: Asked) { let components = path.components(); (asked.parts, asked.core, components) }'],
      [DEEPER, 'fn a() { vec![super::said()] }'],
      ['components/agents/store/deep.rs', 'use super::super::Said;'],
      ['base/db/deep.rs', 'use super::super::Subscriptions;'],
      ['workflows/reports.rs', 'fn a(core: &mut Core) { core.save(While::ItMoves, Keep::Soon, |step| Ok(())); core.view().show(news) }'],
      [COMPONENT, 'fn a(gateway: Gateway) { gateway.with(|core| core.view().index().threads.len()) }'],
      ['shared/api/relay.rs', 'async fn a(gateway: Gateway) { gateway.ask_device(&caller, device, words, what, limit).await }'],
      ['links.rs', 'use super::{Core, workflows::removal}; impl Core { fn a(&mut self) { self.index.index_mut() } }'],
    ],
    [],
  );
});

test('the gateway and a worker use nothing of each other', () => {
  const gatewayManifest = readFileSync(join(root, 'crates/meh-gateway/Cargo.toml'), 'utf8');
  assert.doesNotMatch(gatewayManifest, /^mehd\b/m, 'meh-gateway never depends on mehd');
  const commonManifest = readFileSync(join(root, 'crates/meh-daemon-common/Cargo.toml'), 'utf8');
  assert.doesNotMatch(commonManifest, /^(meh-gateway|mehd)\b/m, 'meh-daemon-common never depends on meh-gateway or mehd');

  each(
    [
      [COMPONENT, 'use meh_daemon_common::group_access;'],
      [COMPONENT, 'use meh_daemon_common::{host_environment, home::Home};'],
      [COMPONENT, 'fn a() { meh_daemon_common::host_environment::path() }'],
      [COMPONENT, 'fn a() { assert!(meh_daemon_common::group_access::is_ok()) }'],
    ],
    ['gateway-asks-its-devices'],
  );

  each(
    [
      ['worker.rs', 'use meh_gateway::Gateway;'],
      ['worker/actor.rs', 'use meh_gateway::{Gateway, Step};'],
      ['local_device.rs', 'use meh_gateway as gateway;'],
      ['runner/engine.rs', 'fn a(gateway: &meh_gateway::Gateway) {}'],
      ['habitat/host.rs', 'fn a() { meh_gateway::random() }'],
      ['worker.rs', 'fn a() { assert!(meh_gateway::is_on()) }'],
      ['doctor.rs', 'use meh_gateway::Gateway;'],
      ['install.rs', 'use meh_gateway::Gateway;'],
      ['connector_cache/statuses.rs', 'use meh_gateway::Gateway;'],
      ['space_folder.rs', 'use meh_gateway::Gateway;'],
      ['remote_git.rs', 'use meh_gateway::Gateway;'],
      ['future_worker_module.rs', 'use meh_gateway::Gateway;'],
    ],
    ['workers-leave-the-gateway-alone'],
    MEHD,
  );
  each(
    [
      ['store/subthread_summary.rs', 'use crate::{gateway_client::GatewayClient, now_ms};'],
      ['store/subthread_summary.rs', 'fn a() { assert!(crate::gateway_client::is_on()) }'],
      ['store/subthread_summary.rs', 'fn a() { meh_gateway::notifications::ring() }'],
    ],
    ['gateway-uses-nothing-built-on-it'],
    MEHD,
  );
  each(
    [
      ['gateway_transfer.rs', 'use meh_gateway::Gateway; use crate::worker::Worker;'],
      ['local_device.rs', 'use meh_link::gateway; fn a(gateway: &Link) { gateway.ask() } mod gateway;'],
      ['worker/tests.rs', 'use meh_gateway::Gateway;'],
    ],
    [],
    MEHD,
  );
});

test('the store uses nothing of what is built on it', () => {
  each(
    [
      ['store/inbox/words.rs', 'use crate::worker::suggestions;'],
      ['store/inbox.rs', 'use crate::{now_ms, worker::{Over, suggestions}};'],
      ['store/inbox.rs', 'use crate::{local_device, now_ms};'],
      ['store/subthread_summary.rs', 'fn a(over: &super::super::worker::Over) {}'],
      ['store.rs', 'use crate::worker as above;'],
      ['store/inbox.rs', 'use crate::harness::on_device;'],
    ],
    ['store-uses-nothing-above'],
    MEHD,
  );
  each(
    [
      ['store/inbox.rs', 'use super::subthread_summary; use crate::now_ms; fn a(worker: &str) { subthread_summary::of(worker) }'],
      ['worker/actor/item_text.rs', 'use crate::worker::suggestions;'],
    ],
    [],
    MEHD,
  );
});

test('a new reason a thread waits for you, or a new kind of item, is not treated like another', () => {
  const says = (arms) => ['tools.rs', `fn a(why: Option<WaitsForYou>) -> &str { match why { Some(WaitsForYou::Failed) => "It failed", ${arms} } }`];
  const of = (arms) => ['store/inbox.rs', `fn a(item: &Item) -> bool { match &item.body { Body::Note { .. } => true, ${arms} } }`];
  each(
    [
      ...['_ => ""', 'Some(_) => "", None => ""', 'Some(other) => "", None => ""', 'None | Some(_) => ""', '_ if is_late => "", None => ""'].map(says),
      ['tools.rs', 'impl WaitsForYou { fn a(self) -> bool { matches!(self, Self::YouStoppedIt | Self::OutOfTurns) } }'],
      ['tools.rs', 'fn a(why: WaitsForYou) -> bool { matches!(why, WaitsForYou::Failed) }'],
      ...['_ => false', 'other => is_new(other)'].map(of),
      ['store/inbox.rs', 'impl Body { fn a(&self) -> bool { match self { Self::Emptied => true, _ => false } } }'],
      ['store/inbox.rs', 'fn a(item: &Item) -> bool { matches!(item.body, Body::Message { .. }) }'],
    ],
    ['each-reason-and-each-item-is-named'],
    MEHD,
  );
  each(
    [
      says('Some(WaitsForYou::CutOff | WaitsForYou::Unknown) => "", None => ""'),
      of('Body::Lost { .. } | Body::Emptied => false'),
      ['tools.rs', 'fn a(mark: Mark) -> bool { matches!(mark, Mark::Failed) }'],
    ],
    [],
    MEHD,
  );
});

test('nothing between the gateway and a device waits without a limit', () => {
  const code = 'fn a() { let (out, orders) = mpsc::unbounded_channel(); }';
  each(
    [
      ['links.rs', code],
      [DEEPER, 'struct A { out: mpsc::UnboundedSender<Order> }'],
    ],
    ['nothing-waits-without-a-limit'],
  );
  each(
    [
      ['local_device.rs', code],
      ['local_device/reporting.rs', code],
      ['link.rs', 'async fn a(orders: UnboundedReceiver<Order>) {}'],
    ],
    ['nothing-waits-without-a-limit'],
    MEHD,
  );
  each([['links.rs', 'fn a() { let (out, orders) = mpsc::channel(MOST_ORDERS); }']], []);
  each([['rpc.rs', code]], [], MEHD);
});
