const USAGE = `node scripts/moderate.mjs who <link>
node scripts/moderate.mjs remove <link> <reason>
node scripts/moderate.mjs block <link or account> <reason>
node scripts/moderate.mjs unblock <link or account>

Needs PUBLISHING_ADMIN_SECRET, and IDENTITY_ADMIN_SECRET to block or unblock.`;

const PUBLISHING = process.env.PUBLISHING_URL ?? 'https://mehusercontent.com';
const IDENTITY = process.env.IDENTITY_URL ?? 'https://id.meh.tools';
const LONGEST_MS = 70_000;
const LINK = /\/s\/([A-Za-z0-9_-]{22,48})$/;
const ACCOUNT = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;

export function parseTarget(text) {
  const token = LINK.exec(text.split(/[?#]/)[0])?.[1];
  if (token) return { token };
  return ACCOUNT.test(text) ? { account: text } : undefined;
}

async function post(origin, path, secretName, body, { fetcher, env }) {
  const secret = env[secretName];
  if (!secret) throw new Error(`Set ${secretName}`);
  const response = await fetcher(`${origin}${path}`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${secret}`, 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(LONGEST_MS),
  });
  const answer = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(`${new URL(origin).host} answered ${response.status}: ${answer.error ?? 'nothing we can read'}`);
  return answer;
}

export async function moderate([action, target, ...words], { fetcher = fetch, env = process.env } = {}) {
  const asked = target && parseTarget(target);
  const reason = words.join(' ').trim();
  const needsReason = action === 'remove' || action === 'block';
  if (!asked || !['who', 'remove', 'block', 'unblock'].includes(action) || (needsReason && !reason)) throw new Error(USAGE);

  const publishing = (path, body) => post(PUBLISHING, `/admin/${path}`, 'PUBLISHING_ADMIN_SECRET', body, { fetcher, env });
  const identity = (path, body) => post(IDENTITY, `/admin/${path}`, 'IDENTITY_ADMIN_SECRET', body, { fetcher, env });

  if (action === 'who') return { publishing: await publishing('who', asked) };
  if (action === 'remove') return checkDeleted({ publishing: await publishing('remove', { ...asked, reason }) });
  if (!env.IDENTITY_ADMIN_SECRET) throw new Error('Set IDENTITY_ADMIN_SECRET');

  const done = { publishing: await publishing(action === 'block' ? 'suspend' : 'unsuspend', { ...asked, reason }) };
  const account = done.publishing.account.id;
  try {
    done.identity = await identity(action, { account, reason });
  } catch (error) {
    throw new Error(`Only half done. ${new URL(PUBLISHING).host} did it for ${account}, but: ${error.message}\nRun it again.`);
  }
  return checkDeleted(done);
}

function checkDeleted(done) {
  const left = done.publishing.account?.blobs_left ?? 0;
  if (left) throw new Error(`The links are gone, but ${left} pages couldn't be deleted from storage. The daily cleanup tries again, or run this again.`);
  return done;
}

if (import.meta.main) {
  try {
    console.log(JSON.stringify(await moderate(process.argv.slice(2)), null, 2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
