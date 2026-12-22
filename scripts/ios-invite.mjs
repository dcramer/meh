import { pathToFileURL } from 'node:url';
import { ownStore } from './app-store.mjs';

export async function invite({ store, emails, groupName = 'Beta', listOnly = false }) {
  const { ask } = store;
  const app = await store.app();
  const group = await store.group(app, groupName);

  if (listOnly) {
    const testers = await ask('GET', `/v1/betaGroups/${group}/betaTesters?limit=200`);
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
      `/v1/betaTesters?filter[apps]=${encodeURIComponent(app)}&filter[email]=${encodeURIComponent(email)}`,
    );
    const tester = existing.data?.[0];
    if (tester) {
      await ask('POST', `/v1/betaGroups/${group}/relationships/betaTesters`, {
        data: [{ type: 'betaTesters', id: tester.id }],
      });
    } else {
      await ask('POST', '/v1/betaTesters', {
        data: {
          type: 'betaTesters',
          attributes: { email },
          relationships: {
            betaGroups: { data: [{ type: 'betaGroups', id: group }] },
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
    const result = await invite({ store: ownStore(), emails, groupName, listOnly });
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
