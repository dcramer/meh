import assert from 'node:assert/strict';
import { generateKeyPairSync } from 'node:crypto';
import test from 'node:test';
import { appStore, makeToken } from './app-store.mjs';
import { invite } from './ios-invite.mjs';

const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'prime256v1' });
const pem = privateKey.export({ type: 'pkcs8', format: 'pem' }).toString();

test('ios-invite creates new testers and adds existing testers to the named TestFlight group', async () => {
  const token = makeToken({ keyId: 'KEY1234567', issuer: 'issuer-id', pem, now: 1700000000 });
  assert.equal(token.split('.').length, 3);

  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    const parsed = new URL(url);
    const body = init.body ? JSON.parse(init.body) : undefined;
    calls.push({ method: init.method, path: parsed.pathname + parsed.search, body });
    const ok = (data) => new Response(JSON.stringify(data), { status: 200 });

    if (parsed.pathname === '/v1/apps') {
      return ok({ data: [{ id: 'app-1', attributes: { bundleId: 'tools.meh.phone' } }] });
    }
    if (parsed.pathname === '/v1/apps/app-1/betaGroups') {
      return ok({ data: [{ id: 'grp-beta', attributes: { name: 'Beta' } }] });
    }
    if (parsed.pathname === '/v1/betaTesters' && init.method === 'GET') {
      assert.equal(parsed.searchParams.get('filter[apps]'), 'app-1');
      const email = parsed.searchParams.get('filter[email]');
      if (email === 'existing@example.com') {
        return ok({ data: [{ id: 'tester-9', attributes: { email } }] });
      }
      return ok({ data: [] });
    }
    if (parsed.pathname === '/v1/betaTesters' && init.method === 'POST') {
      return ok({ data: { id: 'tester-10' } });
    }
    if (parsed.pathname === '/v1/betaGroups/grp-beta/relationships/betaTesters' && init.method === 'POST') {
      return new Response(null, { status: 204 });
    }
    return new Response(JSON.stringify({ errors: [{ detail: 'unexpected' }] }), { status: 404 });
  };

  const result = await invite({
    emails: ['new@example.com', 'existing@example.com'],
    groupName: 'Beta',
    store: appStore({ keyId: 'KEY1234567', issuer: 'issuer-id', pem, fetchImpl }),
  });

  assert.deepEqual(result, { group: 'Beta', invited: ['new@example.com', 'existing@example.com'] });
  assert.deepEqual(
    calls.filter((call) => call.method === 'POST'),
    [
      {
        method: 'POST',
        path: '/v1/betaTesters',
        body: {
          data: {
            type: 'betaTesters',
            attributes: { email: 'new@example.com' },
            relationships: { betaGroups: { data: [{ type: 'betaGroups', id: 'grp-beta' }] } },
          },
        },
      },
      {
        method: 'POST',
        path: '/v1/betaGroups/grp-beta/relationships/betaTesters',
        body: { data: [{ type: 'betaTesters', id: 'tester-9' }] },
      },
    ],
  );
});
