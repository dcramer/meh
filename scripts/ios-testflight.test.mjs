import assert from 'node:assert/strict';
import { generateKeyPairSync } from 'node:crypto';
import { test } from 'node:test';
import { appStore } from './app-store.mjs';
import { forTestFlight, uploadStatus, offer } from './ios-testflight.mjs';

const apple = ({ states, refuses, dislikes, texts = [], groups = [], uploads = [] }) => {
  const asked = [];
  const left = [...states];
  const ask = async (method, path, body) => {
    if (method === 'GET' && path.startsWith('/v1/builds?')) {
      const [processing, outside, inside] = left.length > 1 ? left.shift() : left[0];
      if (!processing) return { data: [] };
      const detail = outside ? [{ type: 'buildBetaDetails', id: 'd1', attributes: { externalBuildState: outside, internalBuildState: inside } }] : [];
      return { data: [{ id: 'b1', attributes: { processingState: processing } }], included: [...detail, ...groups.map((id) => ({ type: 'betaGroups', id }))] };
    }
    if (method === 'GET' && path.startsWith('/v1/apps/a1/buildUploads?')) {
      const query = new URLSearchParams(path.split('?')[1]);
      const states = query.get('filter[state]').split(',');
      return { data: uploads.filter((state) => states.includes(state)).map((state) => ({ attributes: { state: { state }, cfBundleVersion: about.build, cfBundleShortVersionString: about.version } })) };
    }
    if (method === 'GET') return { data: texts };
    asked.push([`${method} ${path}`, body.data]);
    if (body.data.attributes?.whatsNew?.match(dislikes ?? /^$/)) throw Object.assign(new Error('App Store Connect (422)'), { status: 422 });
    if (path === '/v1/betaAppReviewSubmissions' && refuses) throw Object.assign(new Error('App Store Connect (422)'), { codes: [refuses] });
    return {};
  };
  return { asked, store: { ask, app: async () => 'a1', group: async (_, name) => `the ${name} group`, team: async () => 'Us' } };
};
const about = { version: '0.1.2', build: '1500', to: 'beta', notes: 'A nightly.', channel: 'nightly', rest: async () => {} };
const did = (asked) => asked.map(([what]) => what);
const NOTIFY = 'PATCH /v1/buildBetaDetails/d1';
const GIVE = 'POST /v1/betaGroups/the Beta group/relationships/builds';

test('a build goes to the testers once Apple has processed it, and to review if it needs one', async () => {
  const { asked, store } = apple({ states: [[], ['PROCESSING'], ['VALID'], ['VALID', 'PROCESSING'], ['VALID', 'READY_FOR_BETA_SUBMISSION']] });
  assert.match(await offer(store, about), /reviews it first/);
  assert.deepEqual(did(asked), ['POST /v1/betaBuildLocalizations', NOTIFY, GIVE, 'POST /v1/betaAppReviewSubmissions']);
  assert.equal(asked[0][1].attributes.whatsNew, 'A nightly.');
  assert.deepEqual(asked[2][1], [{ type: 'builds', id: 'b1' }]);
});

test('one that Apple let through already is given out', async () => {
  const { asked, store } = apple({ states: [['VALID', 'READY_FOR_BETA_SUBMISSION'], ['VALID', 'BETA_APPROVED']] });
  assert.match(await offer(store, about), /can install it/);
  assert.equal(did(asked).at(-1), 'POST /v1/buildBetaNotifications');
});

test('running it again changes only what differs, and asks for no second review', async () => {
  const texts = [{ id: 't1', attributes: { locale: 'en-US', whatsNew: 'A nightly.' } }];
  const same = apple({ states: [['VALID', 'IN_BETA_TESTING']], texts, groups: ['the Beta group'] });
  assert.match(await offer(same.store, about), /can install it/);
  assert.deepEqual(did(same.asked), [NOTIFY]);
  const longer = apple({ states: [['VALID', 'IN_BETA_REVIEW']], texts, groups: ['the Beta group'] });
  assert.match(await offer(longer.store, { ...about, notes: 'x'.repeat(5000) }), /is reviewing it/);
  assert.equal(longer.asked[0][0], 'PATCH /v1/betaBuildLocalizations/t1');
  assert.ok(longer.asked[0][1].attributes.whatsNew.length <= 4000);
  const without = apple({ states: [['VALID', 'IN_BETA_TESTING']], texts, groups: ['the Beta group'] });
  await offer(without.store, { ...about, notes: undefined });
  assert.deepEqual(did(without.asked), [NOTIFY], 'a run by hand has no notes, and keeps those there are');
});

test('notes that Apple refuses do not keep a build from the testers', async () => {
  const { asked, store } = apple({ states: [['VALID', 'BETA_APPROVED']], dislikes: /^A nightly\.$/ });
  assert.match(await offer(store, about), /can install it/);
  assert.match(asked[1][1].attributes.whatsNew, /may be unstable/);
  assert.ok(did(asked).includes(GIVE));
  const release = apple({ states: [['VALID', 'BETA_APPROVED']], dislikes: /^A nightly/ });
  await offer(release.store, { ...about, channel: 'stable' });
  assert.match(release.asked[1][1].attributes.whatsNew, /^A new version/);
  const none = apple({ states: [['VALID', 'BETA_APPROVED']], dislikes: /./ });
  await offer(none.store, about);
  assert.ok(did(none.asked).includes(GIVE));
});

test('TestFlight gets plain text, cut between two lines', () => {
  assert.equal(forTestFlight('## New\n\n- **Send now** runs `gh`. That\'s [#439](https://x.y/439).\n'), "New\n\n- Send now runs gh. That's #439 (https://x.y/439).");
  const long = forTestFlight(Array.from({ length: 99 }, (_, at) => `- ${at} ${'x'.repeat(60)}`).join('\n'));
  assert.ok(long.length <= 4000);
  assert.match(long, /x{60}\n\nThe rest is on GitHub\.$/);
});

test('one review at a time is fine, and what reaches nobody is not', async () => {
  const states = [['VALID', 'READY_FOR_BETA_SUBMISSION']];
  assert.match(await offer(apple({ states, refuses: 'ENTITY_UNPROCESSABLE.ANOTHER_BUILD_IN_REVIEW' }).store, about), /reviewing an earlier build/);
  await assert.rejects(offer(apple({ states, refuses: 'ENTITY_UNPROCESSABLE.ANOTHER_BUILD_IN_REVIEW' }).store, { ...about, channel: 'stable' }), /reviewing an earlier build/, 'no later build brings a release');
  await assert.rejects(offer(apple({ states, refuses: 'ENTITY_UNPROCESSABLE.BETA_CONTRACT_MISSING' }).store, about), /422/);
  await assert.rejects(offer(apple({ states: [['INVALID']] }).store, about), /couldn't use build 1500: INVALID/);
  for (const state of ['MISSING_EXPORT_COMPLIANCE', 'IN_EXPORT_COMPLIANCE_REVIEW', 'BETA_REJECTED', 'NOT_APPLICABLE']) {
    await assert.rejects(offer(apple({ states: [['VALID', state]] }).store, about), new RegExp(state));
  }
});

test('Apple gets an hour', async () => {
  let clock = 0;
  const rest = async (time) => { clock += time; };
  await assert.rejects(offer(apple({ states: [['PROCESSING']] }).store, { ...about, rest, now: () => clock }), /within an hour/);
});

test('an upload that Apple has not turned into a build yet is not sent again', async () => {
  const knows = (uploads, states = [[]]) => uploadStatus(apple({ states, uploads }).store, about);
  const { store } = apple({ states: [[]], uploads: ['COMPLETE'] });
  assert.equal(await uploadStatus(store, { ...about, build: '999.1' }), 'newer');
  assert.equal(await uploadStatus(store, { ...about, build: '1500.1' }), 'no');
  assert.equal(await knows([]), 'no');
  assert.equal(await knows([], [['PROCESSING']]), 'yes');
  assert.equal(await knows(['PROCESSING']), 'yes');
  assert.equal(await knows(['AWAITING_UPLOAD', 'FAILED']), 'no', 'one that broke off has to be sent again');
});

test('Beta checks the highest iOS build across versions before building a patch', async () => {
  const store = {
    app: async () => 'a1',
    ask: async (_, path) => {
      if (path.startsWith('/v1/builds?')) return { data: [] };
      const query = new URLSearchParams(path.split('?')[1]);
      assert.equal(query.get('filter[platform]'), 'IOS');
      assert.equal(query.get('filter[state]'), 'PROCESSING,COMPLETE');
      assert.equal(query.get('filter[cfBundleShortVersionString]'), null);
      assert.equal(query.get('sort'), '-cfBundleVersion');
      assert.equal(query.get('limit'), '1');
      return { data: [{ attributes: { cfBundleVersion: '2501', cfBundleShortVersionString: '0.5.0' } }] };
    },
  };
  assert.equal(await uploadStatus(store, { version: '0.4.1', build: '2500.1', to: 'beta' }), 'newer');
});

test('a build for the team reaches nobody else, and asks for no review', async () => {
  const outside = 'READY_FOR_BETA_SUBMISSION';
  const team = { ...about, to: 'team' };
  const { asked, store } = apple({ states: [['PROCESSING'], ['VALID', outside, 'PROCESSING'], ['VALID', outside, 'READY_FOR_BETA_TESTING'], ['VALID', outside, 'READY_FOR_BETA_TESTING'], ['VALID', outside, 'IN_BETA_TESTING']] });
  assert.equal(await offer(store, team), 'Everybody in Us can install it');
  assert.deepEqual(did(asked), ['POST /v1/betaBuildLocalizations']);
  for (const inside of ['MISSING_EXPORT_COMPLIANCE', 'PROCESSING_EXCEPTION', 'EXPIRED']) {
    await assert.rejects(offer(apple({ states: [['VALID', outside, inside]] }).store, team), new RegExp(`to the team: ${inside}`));
  }
});

test('the team is who Apple gives every build to, and never testers from outside', async () => {
  const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' });
  const team = (...groups) => appStore({ keyId: 'k', issuer: 'i', pem: privateKey, fetchImpl: async () => Response.json({ data: groups.map((attributes) => ({ attributes })) }) }).team('a1');
  const beta = { name: 'Beta', isInternalGroup: false, hasAccessToAllBuilds: true };
  const byHand = { name: 'By hand', isInternalGroup: true, hasAccessToAllBuilds: false };
  assert.equal(await team(beta, byHand, { name: 'Us', isInternalGroup: true, hasAccessToAllBuilds: true }), 'Us');
  await assert.rejects(team(beta, byHand), /automatic distribution on/);
});
