import { randomBytes } from 'node:crypto';

export const SIGN_IN = 'id.meh.tools';
export const host = 'mehusercontent.com';

const LINK_MS = 30 * 24 * 60 * 60_000;
const live = new Set();

export function answers(method, pathname, key) {
  if (key !== 'Bearer pretend') return [401, { error: 'Sign in again' }];
  if (pathname === '/api/me') return [200, { login: 'dana' }];
  const expires_at_ms = Date.now() + LINK_MS;
  if (method === 'POST' && pathname === '/api/publish') {
    const token = randomBytes(16).toString('base64url');
    live.add(token);
    return [201, { token, url: `https://${host}/s/${token}`, expires_at_ms }];
  }
  const token = pathname.split('/').pop();
  if (!live.has(token)) return [404, { error: 'This link is gone' }];
  if (method === 'DELETE') live.delete(token);
  return [200, { expires_at_ms }];
}
