import { randomBytes } from 'node:crypto';
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';

export const host = 'hooks.acme.example';
const ORIGIN = `https://${host}`;
const IDENTITY = 'https://id.meh.tools';
const FOLDER = resolve(import.meta.dirname, '../../meh-webhook-relay');
const ALGORITHM = 'ML-DSA-65';
const KEY = 'pretend';
const LASTS_S = 3600;

export async function startRelay() {
  const source = (file) => import(join(FOLDER, 'src', file));
  const [{ WebhookRelayService }, { MemoryMessageBus }, { nodeServer }, { DEFAULT_MAX_BODY_BYTES }, jose] = await Promise.all([
    source('service.ts'),
    source('buses/memory.ts'),
    source('node_server.ts'),
    source('config.ts'),
    import(createRequire(join(FOLDER, 'package.json')).resolve('jose')),
  ]);
  const { privateKey, publicKey } = await jose.generateKeyPair(ALGORITHM, { extractable: true });
  const config = {
    publicUrl: ORIGIN,
    allowedGitHubIds: 'everyone',
    identity: { url: IDENTITY, publicKeys: [{ ...(await jose.exportJWK(publicKey)), alg: ALGORITHM, kid: KEY }] },
    adminSecret: randomBytes(32).toString('hex'),
    maxBodyBytes: DEFAULT_MAX_BODY_BYTES,
  };
  const service = new WebhookRelayService(config, new MemoryMessageBus());
  const server = nodeServer(service);
  return {
    grants(form) {
      if (form.get('resource') !== ORIGIN) return undefined;
      const now = Math.floor(Date.now() / 1000);
      const claims = { iss: IDENTITY, aud: ORIGIN, sub: 'dana', client_id: 'meh', login: 'dana', github_id: 1, iat: now, exp: now + LASTS_S };
      return new jose.SignJWT(claims).setProtectedHeader({ alg: ALGORITHM, typ: 'at+jwt', kid: KEY }).sign(privateKey);
    },
    respond: (request, response) => server.emit('request', request, response),
    send: (url, headers, body) => service.handle(new Request(url, { method: 'POST', headers, body })),
  };
}
