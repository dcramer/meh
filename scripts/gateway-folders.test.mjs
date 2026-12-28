import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import test from 'node:test';

const root = resolve(import.meta.dirname, '..');
const astGrep = join(root, 'web/conversation/node_modules/.bin/ast-grep');
const GATEWAY = 'crates/mehd/src/gateway';

function refused(file, code) {
  const folder = mkdtempSync(join(tmpdir(), 'meh-rules-'));
  try {
    for (const its of ['rules', 'sgconfig.yml']) cpSync(join(root, its), join(folder, its), { recursive: true });
    const path = join(folder, GATEWAY, file);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, code);
    const { stdout, stderr } = spawnSync(astGrep, ['scan', '--json=compact'], { cwd: folder, encoding: 'utf8' });
    assert.ok(stdout, stderr);
    return [...new Set(JSON.parse(stdout).map(({ ruleId }) => ruleId))];
  } finally {
    rmSync(folder, { recursive: true });
  }
}

const each = (files, expected) => {
  for (const [file, code] of files) assert.deepEqual(refused(file, code), expected, `${file}: ${code}`);
};

const COMPONENT = 'components/agents.rs';
const DEEPER = 'components/agents/store.rs';

test('a component never uses another one, or what is above it', () => {
  each(
    [
      [COMPONENT, 'use crate::gateway::components::skills;'],
      [COMPONENT, 'use crate::gateway::{Result, components::skills::State};'],
      [COMPONENT, 'use crate::{gateway::{Step, components::{skills}}, now_ms};'],
      [COMPONENT, 'fn a(step: &mut Step) { crate::gateway::components::skills::add(step) }'],
      [COMPONENT, 'fn a(state: &crate::gateway::components::skills::State) {}'],
      [COMPONENT, 'use crate::gateway; fn a() { gateway::components::skills::add() }'],
      [COMPONENT, 'use crate::gateway::workflows::removal;'],
      [COMPONENT, 'use crate::gateway::{Components};'],
      [COMPONENT, 'use crate::gateway::{Core, Step};'],
      [DEEPER, 'use crate::gateway::components::skills;'],
      ['components.rs', 'use crate::gateway::workflows::removal;'],
    ],
    ['gateway-components-stay-apart'],
  );
});

test('shared never uses a component, and the base uses neither', () => {
  each(
    [
      ['shared/access.rs', 'use crate::gateway::components::agents;'],
      ['shared/access.rs', 'use crate::gateway::workflows::fit;'],
    ],
    ['gateway-components-stay-apart'],
  );
  each(
    [
      ['base/subscriptions.rs', 'use crate::gateway::components::agents;'],
      ['base/subscriptions.rs', 'use crate::gateway::{Result, workflows::fit};'],
      ['base/subscriptions.rs', 'use crate::gateway::Core;'],
    ],
    ['gateway-components-stay-apart'],
  );
  each(
    [
      ['base/subscriptions.rs', 'use crate::gateway::shared::Access;'],
      ['base/subscriptions.rs', 'use crate::gateway::{Result, shared::Access};'],
      ['base/subscriptions.rs', 'fn a(step: &crate::gateway::Step) {}'],
      ['base.rs', 'use crate::gateway::Gateway;'],
    ],
    ['gateway-base-uses-nothing-above'],
  );
});

test('nothing in the folders uses what is beside them', () => {
  each(
    [
      [COMPONENT, 'use crate::gateway::links::Link;'],
      [COMPONENT, 'use crate::gateway::{Result, links::{Link}};'],
      [COMPONENT, 'use crate::{gateway::{links}};'],
      [COMPONENT, 'fn a() { crate::gateway::links::Link() }'],
      [COMPONENT, 'fn a(store: &crate::gateway::Store) {}'],
      [COMPONENT, 'use crate::gateway::*;'],
      [COMPONENT, 'use crate::gateway as all;'],
      [COMPONENT, 'use crate::gateway::{self as all};'],
      ['base/db.rs', 'use crate::gateway::store::Store;'],
      ['shared/access.rs', 'use crate::gateway::{base::Subscriptions, transfer::OutgoingTransfer};'],
      ['workflows/reports.rs', 'use crate::gateway::{Core, links::Link};'],
    ],
    ['gateway-folders-use-nothing-beside-them'],
  );
});

test('only what has to do with the whole gateway is beside the folders', () => {
  const files = readdirSync(join(root, GATEWAY)).filter((name) => name.endsWith('.rs'));
  const folders = ['base.rs', 'components.rs', 'shared.rs', 'workflows.rs'];
  const beside = files.filter((name) => !folders.includes(name)).sort();
  assert.deepEqual(beside, ['bench.rs', 'http.rs', 'links.rs', 'save.rs', 'store.rs', 'transfer.rs']);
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
      ['workflows.rs', 'use super::lending;'],
      ['../gateway.rs', 'use super::worker::Worker;'],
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
      ['workflows/work.rs', 'fn a() { tokio::spawn(run()); }'],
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
      [COMPONENT, 'impl Adds for crate::gateway::Step<\'_> {}'],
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
      [COMPONENT, 'fn a() { tracing::info!("{}", crate::gateway::usage::total()) }'],
      ['workflows/start.rs', 'fn a() { vec![(crate::gateway::links::Link(),)] }'],
      ['workflows/start.rs', 'fn a(core: &mut Core) { matches!(core.index.index_mut(), _) }'],
    ],
    ['gateway-isnt-hidden-in-a-macro'],
  );
});

test('what goes down, and tests, are left alone', () => {
  each(
    [
      [COMPONENT, 'mod store; use crate::gateway::{Result, Step, View, base::Tx, shared::Access}; pub(super) struct State;'],
      [COMPONENT, '#[cfg(test)] mod tests { use super::*; use crate::gateway::{bench::Bench, components::skills}; }'],
      ['components/agents/tests.rs', 'use super::*; use crate::gateway::{bench::Bench, workflows::removal};'],
      [DEEPER, 'use super::{Said, SaidBy}; use crate::gateway::base::Tx;'],
      ['base/subscriptions.rs', 'use super::db; impl Subscriptions { pub fn index_mut(&mut self) {} }'],
      ['shared/access.rs', 'use super::settings; use crate::gateway::{Gateway, shared::devices};'],
      ['workflows/start.rs', 'use crate::gateway::{Components, Core, components::agents}; fn a(step: &Step) { step.parts() }'],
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
  each(
    [
      [COMPONENT, 'use crate::worker::Worker;'],
      [COMPONENT, 'use crate::{gateway::Step, worker::Worker};'],
      [COMPONENT, 'use crate::{local_device, now_ms};'],
      [COMPONENT, 'use crate::{runner::{RunId, Runtime}, now_ms};'],
      [COMPONENT, 'use crate::{habitat as lives, now_ms};'],
      [COMPONENT, 'use crate::store::*;'],
      [COMPONENT, 'fn a() { crate::repository::head() }'],
      [COMPONENT, 'fn a(worker: &crate::worker::Worker) {}'],
      [COMPONENT, 'fn a() { assert!(crate::worker::is_on()) }'],
      [COMPONENT, 'async fn a() { tokio::select! { _ = crate::local_device::ends() => {} } }'],
      ['shared/api/relay.rs', 'use crate::cli::devices::say;'],
      ['workflows/threads/sending.rs', 'use crate::worker::WorkerError;'],
      ['../gateway.rs', 'use crate::worker::Worker;'],
      ['transfer/send.rs', 'use crate::{now_ms, worker::Worker};'],
      [COMPONENT, 'use crate::install::ReleaseSources;'],
      [COMPONENT, 'use crate::{connector_cache::ConnectorCache, now_ms};'],
    ],
    ['gateway-asks-its-devices'],
  );
  each(
    [
      ['../worker.rs', 'use crate::gateway::Gateway;'],
      ['../worker/actor.rs', 'use crate::{gateway::{Gateway, Step}, now_ms};'],
      ['../local_device.rs', 'use crate::{gateway, now_ms};'],
      ['../runner/engine.rs', 'fn a(gateway: &crate::gateway::Gateway) {}'],
      ['../habitat/host.rs', 'fn a() { crate::gateway::random() }'],
      ['../local_device/prs.rs', 'fn a() { super::super::gateway::random() }'],
      ['../worker.rs', 'fn a() { assert!(crate::gateway::is_on()) }'],
      ['../worker.rs', 'fn a() { vec![super::gateway::random()] }'],
      ['../doctor.rs', 'use crate::gateway::Gateway;'],
      ['../install.rs', 'use crate::gateway::Gateway;'],
      ['../connector_cache/statuses.rs', 'use crate::gateway::Gateway;'],
    ],
    ['workers-leave-the-gateway-alone'],
  );
  each(
    [
      [COMPONENT, 'use crate::{gateway_client::GatewayClient, now_ms};'],
      ['http.rs', 'use crate::git_proxy::GitProxy;'],
      ['../gateway.rs', 'fn a(client: &crate::gateway_client::GatewayClient) {}'],
      ['store.rs', 'use crate::gateway_transfer::request_restart;'],
      ['http.rs', 'use crate::{gateway_server, ports};'],
      ['../store/news.rs', 'use crate::{gateway_client::GatewayClient, now_ms};'],
      ['../store/news.rs', 'fn a() { assert!(crate::gateway_client::is_on()) }'],
    ],
    ['gateway-uses-nothing-built-on-it'],
  );
  each(
    [
      [COMPONENT, 'mod store; use store::Kept; use crate::{gateway::shared::devices::store, thread_validation::ThreadValidationError};'],
      [COMPONENT, 'fn a(worker: DeviceId) { let store = store::open(worker); }'],
      [COMPONENT, '#[cfg(test)] mod tests { use crate::worker::Worker; }'],
      ['components/agents/tests.rs', 'use crate::mcp_proxy::names;'],
      ['bench.rs', 'use crate::worker::Worker;'],
      ['../gateway_transfer.rs', 'use crate::{gateway::Gateway, worker::Worker};'],
      ['../local_device.rs', 'use meh_link::gateway; fn a(gateway: &Link) { gateway.ask() } mod gateway;'],
      ['../worker/tests.rs', 'use crate::gateway::Gateway;'],
    ],
    [],
  );
});

test('what the gateway and a worker share uses neither of them', () => {
  each(
    [
      ['../thread_validation.rs', 'use crate::gateway::Gateway;'],
      ['../database_copy.rs', 'use crate::gateway::Gateway;'],
      ['../operation_lock.rs', 'use crate::{gateway::GatewayError, now_ms};'],
      ['../git_request.rs', 'use crate::{git_proxy, now_ms};'],
      ['../git_request/push.rs', 'fn a() { assert!(crate::gateway_client::is_on()) }'],
      ['../config.rs', 'use crate::{gateway_transfer, host_environment};'],
      ['../update/rollback.rs', 'fn a() { crate::gateway_transfer::restart(own) }'],
      ['../update.rs', 'use crate::local_device::LocalDevice;'],
      ['../update/rollback.rs', 'use crate::{home::Home, worker::Worker};'],
      ['../migrate.rs', 'use crate::{now_ms, steps::list};'],
      ['../mcp_servers/server_names.rs', 'use crate::store::connector_names::Names;'],
      ['../mcp_servers.rs', 'use crate::{mcp::Refusal, mcp_proxy::names};'],
      ['../mcp_servers/connection_status.rs', 'use crate::connector_cache::ConnectorCache;'],
      ['../agent_releases.rs', 'use super::install::InstallError;'],
      ['../agent_releases/npm_registry.rs', 'use super::super::{install, now_ms};'],
      ['../native_agents.rs', 'use crate::harness::on_device;'],
      ['../secrets.rs', 'use crate::{now_ms, runner::Cloud};'],
      ['../packs.rs', 'fn a(from: &crate::repository::Head) {}'],
      ['../formatting.rs', 'fn a() { vec![crate::cli::devices::say()] }'],
      ['../agent_releases.rs', 'use crate::link::Here;'],
      ['../formatting.rs', 'use crate::{now_ms, subthread_notifications};'],
      ['../migrate.rs', 'use super::steps::list;'],
      ['../mcp_servers/server_names.rs', 'use super::super::store::connector_names::Names;'],
      ['../update.rs', 'use self::super::gateway_client::GatewayClient;'],
    ],
    ['shared-modules-use-nothing-above'],
  );
  each(
    [
      ['../update/rollback.rs', '#[cfg(test)] mod tests { use crate::gateway::STEPS; }'],
      ['../mcp_servers.rs', 'use crate::secrets::sign_in; use meh_link::api::connectors; fn a(tools: &Tools) { tools.install() }'],
      ['../mcp/skills.rs', 'use super::hidden::Hidden; use crate::packs::copy;'],
      ['../agent_releases/google.rs', 'use super::release_policy::ReleasePolicy;'],
    ],
    [],
  );
});

test('the store uses nothing of what is built on it', () => {
  each(
    [
      ['../store/inbox/words.rs', 'use crate::worker::offers;'],
      ['../store/inbox.rs', 'use crate::{now_ms, worker::{Over, offers}};'],
      ['../store/inbox.rs', 'use crate::{local_device, now_ms};'],
      ['../store/news.rs', 'fn a() { crate::gateway::notifications::ring() }'],
      ['../store/news.rs', 'fn a(over: &super::super::worker::Over) {}'],
      ['../store.rs', 'use crate::worker as above;'],
      ['../store/inbox.rs', 'use crate::harness::on_device;'],
    ],
    ['store-uses-nothing-above'],
  );
  each(
    [
      ['../store/inbox.rs', 'use super::news; use crate::now_ms; fn a(worker: &str) { news::of(worker) }'],
      ['../worker/actor/item_text.rs', 'use crate::worker::offers;'],
    ],
    [],
  );
});

test('a new reason a thread waits for you, or a new kind of item, is not treated like another', () => {
  const says = (arms) => ['../tools.rs', `fn a(why: Option<WaitsForYou>) -> &str { match why { Some(WaitsForYou::Failed) => "It failed", ${arms} } }`];
  const of = (arms) => ['store/inbox.rs', `fn a(item: &Item) -> bool { match &item.body { Body::Note { .. } => true, ${arms} } }`];
  each(
    [
      ...['_ => ""', 'Some(_) => "", None => ""', 'Some(other) => "", None => ""', 'None | Some(_) => ""', '_ if is_late => "", None => ""'].map(says),
      ['../tools.rs', 'impl WaitsForYou { fn a(self) -> bool { matches!(self, Self::YouStoppedIt | Self::OutOfTurns) } }'],
      ['../tools.rs', 'fn a(why: WaitsForYou) -> bool { matches!(why, WaitsForYou::Failed) }'],
      ...['_ => false', 'other => is_new(other)'].map(of),
      ['store/inbox.rs', 'impl Body { fn a(&self) -> bool { match self { Self::Emptied => true, _ => false } } }'],
      ['store/inbox.rs', 'fn a(item: &Item) -> bool { matches!(item.body, Body::Message { .. }) }'],
    ],
    ['each-reason-and-each-item-is-named'],
  );
  each(
    [
      says('Some(WaitsForYou::CutOff | WaitsForYou::Unknown) => "", None => ""'),
      of('Body::Lost { .. } | Body::Emptied => false'),
      ['../tools.rs', 'fn a(mark: Mark) -> bool { matches!(mark, Mark::Failed) }'],
    ],
    [],
  );
});

test('nothing between the gateway and a device waits without a limit', () => {
  const code = 'fn a() { let (out, orders) = mpsc::unbounded_channel(); }';
  each(
    [
      ['links.rs', code],
      [DEEPER, 'struct A { out: mpsc::UnboundedSender<Order> }'],
      ['../local_device.rs', code],
      ['../local_device/reporting.rs', code],
      ['../link.rs', 'async fn a(orders: UnboundedReceiver<Order>) {}'],
    ],
    ['nothing-waits-without-a-limit'],
  );
  each(
    [
      ['links.rs', 'fn a() { let (out, orders) = mpsc::channel(MOST_ORDERS); }'],
      ['../rpc.rs', code],
    ],
    [],
  );
});
