import assert from 'node:assert/strict';
import { test } from 'node:test';
import { moderate, parseTarget } from './moderate.mjs';

const TOKEN = 'abcdefghijklmnopqrstuv';
const LINK = `https://mehusercontent.com/s/${TOKEN}`;
const ACCOUNT = '0b0f4b0e-3a3c-4f0c-9c38-0a4c5f9f2b11';
const env = { PUBLISHING_ADMIN_SECRET: 'p', IDENTITY_ADMIN_SECRET: 'i' };

function services({ identityStatus = 200, blobsLeft = 0 } = {}) {
  const calls = [];
  const fetcher = async (url, { headers, body }) => {
    calls.push([url, headers.Authorization, JSON.parse(body)]);
    if (url.includes('id.meh.tools')) return Response.json({ blocked: true, github_id: 7 }, { status: identityStatus });
    return Response.json({ account: { id: ACCOUNT, blobs_left: blobsLeft } });
  };
  return { calls, fetcher, env };
}

test('a target is a link or an account', () => {
  assert.deepEqual(parseTarget(`${LINK}?x=1#y`), { token: TOKEN });
  assert.deepEqual(parseTarget(ACCOUNT), { account: ACCOUNT });
  assert.equal(parseTarget('dana'), undefined);
});

test('blocking stops publishing first, then the sign-in, then publishing with any other account of that person', async () => {
  const { calls, ...options } = services();
  await moderate(['block', LINK, 'sends', 'malware'], options);
  assert.deepEqual(calls, [
    ['https://mehusercontent.com/admin/suspend', 'Bearer p', { token: TOKEN, reason: 'sends malware' }],
    ['https://id.meh.tools/admin/block', 'Bearer i', { account: ACCOUNT, reason: 'sends malware' }],
    ['https://mehusercontent.com/admin/suspend', 'Bearer p', { account: ACCOUNT, github_id: 7, reason: 'sends malware' }],
  ]);
});

test('half a block, or a page that stayed in storage, is an error', async () => {
  await assert.rejects(moderate(['block', LINK, 'x'], services({ identityStatus: 503 })), /Only partly done/);
  await assert.rejects(moderate(['remove', LINK, 'x'], services({ blobsLeft: 2 })), /2 pages couldn't be deleted/);
});

test('nothing is sent without a reason or a secret', async () => {
  const { calls, fetcher } = services();
  await assert.rejects(moderate(['block', LINK], { fetcher, env }), /needs|Needs/);
  await assert.rejects(moderate(['block', LINK, 'x'], { fetcher, env: { PUBLISHING_ADMIN_SECRET: 'p' } }), /IDENTITY_ADMIN_SECRET/);
  assert.deepEqual(calls, []);
});
