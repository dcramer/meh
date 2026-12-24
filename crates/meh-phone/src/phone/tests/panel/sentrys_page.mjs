import { registerHooks } from 'node:module';

const from = (path) => new URL(`../../../../../../${path}`, import.meta.url).href;
const MEH = from('crates/meh-extensions/engine/src/meh.js');
registerHooks({ resolve: (name, about, next) => (name === 'meh' ? { url: MEH, format: 'module', shortCircuit: true } : next(name, about)) });

const { default: sentry } = await import(from('extensions/sentry/tools.meh/main.ts'));
const { reads } = await import(from('scripts/look/sentrys_api.mjs'));

const US = 'https://us.sentry.io';
const SCOPES = ['org:read'];
const THERE = { signed_in: true, user_id: '1' };
const sends_to = { label: 'acme/calculator', value: { region: US, organization: 'acme', project: '101', slug: 'calculator' } };

const get = async (url) => {
  const { status, body } = reads(new URL(url), SCOPES);
  if (status !== 200) throw new Error(`us.sentry.io answered ${status}`);
  return structuredClone(body);
};
const draws = async (at = null, about = { account: THERE, sends_to }) => ({ at, view: await sentry.page.render({ ...about, get }, at ?? undefined) });

const all = await draws();
const rows = all.view.children.flatMap((part) => part.rows ?? []);
const change = rows.find(({ title }) => title === 'claude-opus-5-5 got slower');
const project = rows.find(({ title }) => title === 'calc');

console.log(
  JSON.stringify({
    all,
    project: await draws(project.open),
    sample: await draws({ range: 'sample' }),
    change: await draws(change.open),
    nowhere: await draws(null, { account: THERE }),
    nobody: await draws(null, { account: { signed_in: true }, sends_to }),
  }),
);
