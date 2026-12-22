import { sign } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const BUNDLE_ID = 'tools.meh.phone';

const b64u = (value) => Buffer.from(value).toString('base64url');

export function makeToken({ keyId, issuer, pem, now = Math.floor(Date.now() / 1000) }) {
  const header = b64u(JSON.stringify({ alg: 'ES256', kid: keyId, typ: 'JWT' }));
  const payload = b64u(JSON.stringify({ iss: issuer, iat: now, exp: now + 300, aud: 'appstoreconnect-v1' }));
  const input = `${header}.${payload}`;
  const signature = sign('sha256', Buffer.from(input), { key: pem, dsaEncoding: 'ieee-p1363' });
  return `${input}.${b64u(signature)}`;
}

export async function invite({
  emails,
  groupName = 'Beta',
  listOnly = false,
  keyId,
  issuer,
  pem,
  baseUrl = 'https://api.appstoreconnect.apple.com',
  fetchImpl = fetch,
}) {
  const token = makeToken({ keyId, issuer, pem });
  const ask = async (method, path, body) => {
    const headers = { Authorization: `Bearer ${token}`, Accept: 'application/json' };
    if (body !== undefined) headers['Content-Type'] = 'application/json';
    const response = await fetchImpl(`${baseUrl}${path}`, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await response.text();
    const json = text ? JSON.parse(text) : {};
    if (!response.ok) {
      const detail = json.errors?.map((one) => one.detail || one.title).join('; ') || text || `${response.status}`;
      throw new Error(`App Store Connect (${response.status}): ${detail}`);
    }
    return json;
  };

  const apps = await ask('GET', `/v1/apps?filter[bundleId]=${encodeURIComponent(BUNDLE_ID)}`);
  const app = apps.data?.[0];
  if (!app) throw new Error(`couldn't find ${BUNDLE_ID} in App Store Connect`);

  const groups = await ask('GET', `/v1/apps/${app.id}/betaGroups`);
  const group = groups.data?.find((one) => one.attributes?.name === groupName);
  if (!group) {
    const known = (groups.data ?? []).map((one) => one.attributes?.name).filter(Boolean).join(', ');
    throw new Error(`no TestFlight group named "${groupName}" (found: ${known || 'none'})`);
  }

  if (listOnly) {
    const testers = await ask('GET', `/v1/betaGroups/${group.id}/betaTesters?limit=200`);
    return {
      group: groupName,
      testers: (testers.data ?? []).map((one) => one.attributes?.email).filter(Boolean),
    };
  }

  const invited = [];
  for (const raw of emails) {
    const email = raw.trim();
    if (!email || !email.includes('@')) throw new Error(`"${raw}" doesn't look like an email address`);
    const existing = await ask(
      'GET',
      `/v1/betaTesters?filter[apps]=${encodeURIComponent(app.id)}&filter[email]=${encodeURIComponent(email)}`,
    );
    const tester = existing.data?.[0];
    if (tester) {
      await ask('POST', `/v1/betaGroups/${group.id}/relationships/betaTesters`, {
        data: [{ type: 'betaTesters', id: tester.id }],
      });
    } else {
      await ask('POST', '/v1/betaTesters', {
        data: {
          type: 'betaTesters',
          attributes: { email },
          relationships: {
            betaGroups: { data: [{ type: 'betaGroups', id: group.id }] },
          },
        },
      });
    }
    invited.push(email);
  }
  return { group: groupName, invited };
}

function parseArgs(argv) {
  let groupName = 'Beta';
  let listOnly = false;
  const emails = [];
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--group') {
      if (i + 1 >= argv.length) throw new Error('--group needs a group name');
      groupName = argv[++i];
    } else if (arg === '--list') {
      listOnly = true;
    } else if (arg.startsWith('-')) {
      throw new Error(`unknown option ${arg}`);
    } else {
      emails.push(arg);
    }
  }
  if (!listOnly && emails.length === 0) {
    throw new Error('pass one or more emails, or --list: ./dev ios invite person@example.com');
  }
  return { groupName, listOnly, emails };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const { groupName, listOnly, emails } = parseArgs(process.argv.slice(2));
    const keyId = process.env.APPLE_KEY_ID || '';
    const issuer = process.env.APPLE_ISSUER || '';
    const keyPath = process.env.APPLE_KEY_PATH || '';
    if (!keyId || !issuer || !keyPath) {
      throw new Error('set up the App Store Connect .p8 key first (docs/releasing.md)');
    }
    const pem = readFileSync(keyPath, 'utf8');
    const result = await invite({
      emails,
      groupName,
      listOnly,
      keyId,
      issuer,
      pem,
      baseUrl: process.env.APPLE_API_BASE || 'https://api.appstoreconnect.apple.com',
    });
    if (listOnly) {
      for (const email of result.testers) console.log(email);
    } else {
      for (const email of result.invited) console.log(`invited ${email} to ${result.group}`);
    }
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
