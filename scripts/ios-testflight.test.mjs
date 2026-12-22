import assert from 'node:assert/strict';
import { test } from 'node:test';
import { has, offer } from './ios-testflight.mjs';

const apple = ({ states, refuses, texts = [], groups = [], uploads = [] }) => {
  const asked = [];
  const left = [...states];
  const ask = async (method, path, body) => {
    if (method === 'GET' && path.startsWith('/v1/builds?')) {
      const [processing, outside] = left.length > 1 ? left.shift() : left[0];
      if (!processing) return { data: [] };
      const detail = outside ? [{ type: 'buildBetaDetails', id: 'd1', attributes: { externalBuildState: outside } }] : [];
      return { data: [{ id: 'b1', attributes: { processingState: processing } }], included: [...detail, ...groups.map((id) => ({ type: 'betaGroups', id }))] };
    }
    if (method === 'GET' && path.startsWith('/v1/apps/a1/buildUploads?')) return { data: uploads.map((state) => ({ attributes: { state: { state } } })) };
    if (method === 'GET') return { data: texts };
    asked.push([`${method} ${path}`, body.data]);
    if (path === '/v1/betaAppReviewSubmissions' && refuses) throw Object.assign(new Error('App Store Connect (422)'), { codes: [refuses] });
    return {};
  };
  return { asked, store: { ask, app: async () => 'a1', group: async (_, name) => `the ${name} group` } };
};
const about = { version: '0.1.2', build: '1500', notes: 'A nightly.', rest: async () => {} };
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
  assert.equal(longer.asked[0][1].attributes.whatsNew.length, 4000);
});

test('one review at a time is fine, and what reaches nobody is not', async () => {
  const states = [['VALID', 'READY_FOR_BETA_SUBMISSION']];
  assert.match(await offer(apple({ states, refuses: 'ENTITY_UNPROCESSABLE.ANOTHER_BUILD_IN_REVIEW' }).store, about), /reviewing an earlier build/);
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
  const knows = (uploads, states = [[]]) => has(apple({ states, uploads }).store, about);
  assert.equal(await knows([]), false);
  assert.equal(await knows([], [['PROCESSING']]), true);
  assert.equal(await knows(['PROCESSING']), true);
  assert.equal(await knows(['AWAITING_UPLOAD', 'FAILED']), false, 'one that broke off has to be sent again');
});
