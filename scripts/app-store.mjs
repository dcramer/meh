import { sign } from 'node:crypto';
import { readFileSync } from 'node:fs';

const BUNDLE_ID = 'tools.meh.phone';
const EACH_ANSWER_WITHIN = 60_000;

const b64u = (value) => Buffer.from(value).toString('base64url');

export function makeToken({ keyId, issuer, pem, now = Math.floor(Date.now() / 1000) }) {
  const header = b64u(JSON.stringify({ alg: 'ES256', kid: keyId, typ: 'JWT' }));
  const payload = b64u(JSON.stringify({ iss: issuer, iat: now, exp: now + 300, aud: 'appstoreconnect-v1' }));
  const input = `${header}.${payload}`;
  const signature = sign('sha256', Buffer.from(input), { key: pem, dsaEncoding: 'ieee-p1363' });
  return `${input}.${b64u(signature)}`;
}

export function appStore({ keyId, issuer, pem, baseUrl = 'https://api.appstoreconnect.apple.com', fetchImpl = fetch }) {
  const ask = async (method, path, body) => {
    const headers = { Authorization: `Bearer ${makeToken({ keyId, issuer, pem })}`, Accept: 'application/json' };
    if (body !== undefined) headers['Content-Type'] = 'application/json';
    const response = await fetchImpl(`${baseUrl}${path}`, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(EACH_ANSWER_WITHIN),
    });
    const text = await response.text();
    if (response.ok) return text ? JSON.parse(text) : {};
    let errors;
    try {
      ({ errors } = JSON.parse(text));
    } catch {}
    const detail = errors?.map((one) => one.detail || one.title).join('; ') || text || `${response.status}`;
    throw Object.assign(new Error(`App Store Connect (${response.status}): ${detail}`), { status: response.status, codes: errors?.map((one) => one.code) ?? [] });
  };
  return {
    ask,
    async app() {
      const apps = await ask('GET', `/v1/apps?filter[bundleId]=${encodeURIComponent(BUNDLE_ID)}`);
      const app = apps.data?.[0];
      if (!app) throw new Error(`couldn't find ${BUNDLE_ID} in App Store Connect`);
      return app.id;
    },
    async team(app) {
      const groups = await ask('GET', `/v1/apps/${app}/betaGroups`);
      const teams = (groups.data ?? []).filter(({ attributes }) => attributes?.isInternalGroup && attributes.hasAccessToAllBuilds);
      if (!teams.length) throw new Error('no TestFlight group for the team. In App Store Connect > meh.tools > TestFlight, add one under Internal Testing with automatic distribution on');
      return teams.map((one) => one.attributes.name).join(', ');
    },
    async group(app, name) {
      const groups = await ask('GET', `/v1/apps/${app}/betaGroups`);
      const group = groups.data?.find((one) => one.attributes?.name === name);
      if (group) return group.id;
      const known = (groups.data ?? []).map((one) => one.attributes?.name).filter(Boolean).join(', ');
      throw new Error(`no TestFlight group named "${name}" (found: ${known || 'none'})`);
    },
  };
}

export function ownStore() {
  const { APPLE_KEY_ID: keyId, APPLE_ISSUER: issuer, APPLE_KEY_PATH: path, APPLE_API_BASE: baseUrl } = process.env;
  if (!keyId || !issuer || !path) throw new Error('set up the App Store Connect .p8 key first (docs/releasing.md)');
  return appStore({ keyId, issuer, pem: readFileSync(path, 'utf8'), ...(baseUrl && { baseUrl }) });
}
