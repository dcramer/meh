import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { fromAnswer, write } from '../nightly-notes.mjs';
import { ask, request } from './ask.mjs';

const commit = (letter, more) => ({ hash: `${letter}1`.repeat(20), subject: 'feat(app): Do it', kind: 'feat', title: 'Do it', text: 'So it does.', lines: 1, isOnPhones: false, ...more });
const found = [commit('a'), commit('b', { isOnPhones: true })];
const [a, b] = found.map((one) => one.hash.slice(0, 12));
const line = (more) => ({ lead: 'It works.', rest: '', commits: [a], phone: false, ...more });
const answer = (parts) => JSON.stringify({ new: [], changed: [], fixed: [], ...parts });
const message = (content) => ({ type: 'message', content: [content] });
const openai = (body, ok = true, status = 200) => async () => ({ ok, status, json: async () => body });

test('a line is only kept if all its commits were sent, and it is short, plain text', () => {
  const bad = [
    { commits: [] }, { commits: ['c'.repeat(12)] }, { commits: [a, 'c'.repeat(12)] }, { commits: ['a'] }, { commits: a }, { commits: [''] }, { commits: [{}] }, { commits: [[a]] },
    { lead: '' }, { lead: 'x'.repeat(91) }, { lead: 7 }, { rest: 'x'.repeat(301) }, { rest: null },
    { rest: 'See https://example.com.' }, { rest: 'See WWW.example.com' }, { rest: 'See `https:`//example.org' }, { lead: '``' }, { rest: 'Write to me@example.com' }, { rest: `From ${a}` },
  ];
  for (const more of bad) assert.equal(fromAnswer(answer({ new: [line(more)] }), found), null, JSON.stringify(more));
  assert.equal(fromAnswer(answer({ new: [line({ rest: ' ' }), line(bad[0])] }), found).length, 1);
  assert.equal(fromAnswer(answer({ new: [line(), line(bad[0]), line(bad[1])] }), found), null, 'too much of it is wrong to trust the rest');
});

test('what is no answer leaves the titles', () => {
  for (const none of ['', 'null', '[]', '{"new":', answer({}), '{"new":{"length":3}}', `"${'x'.repeat(70_000)}"`]) {
    const { page, isDropped } = write({ from: 'c', found }, 'v0.1.1-dev.1', 'v0.1.1-dev.2', none);
    assert.match(page, /\n- Do it\n/, none.slice(0, 20));
    assert.equal(isDropped, none !== '', 'somebody has to hear of it');
  }
});

test('phones get only what is on phones', () => {
  const said = answer({ new: [line({ phone: true }), line({ lead: 'Turn `it`,', rest: 'and @you see <b>.', commits: [b], phone: true }), line({ lead: 'Not there.', commits: [b] })] });
  const { page, phone } = write({ from: 'c', found }, 'v0.1.1-dev.1', 'v0.1.1-dev.2', said);
  assert.equal(phone, 'New\n\n- Turn it, and @you see <b>.');
  assert.match(page, /\n- \*\*It works\.\*\*\n- \*\*Turn `it`,\*\* and @\u200byou see \\<b\\>\.\n/);
});

test('it asks once, and keeps nothing at OpenAI', async () => {
  const calls = [];
  const said = { status: 'completed', output: [{ type: 'reasoning' }, message({ type: 'output_text', text: '{\n "new": []}' })], usage: { input_tokens: 20_000, output_tokens: 10_000 } };
  const call = async (...args) => calls.push(args) && openai(said)();
  assert.deepEqual(await ask(found, 'key', call), { answer: '{"new":[]}', cost: '20000 tokens sent and 10000 back, for 0.70 cents' });
  assert.equal(calls.length, 1);
  const [url, { headers, body, signal }] = calls[0];
  assert.equal(url, 'https://api.openai.com/v1/responses');
  assert.equal(headers.authorization, 'Bearer key');
  assert.ok(signal instanceof AbortSignal);
  const { model, reasoning, store, instructions, input } = JSON.parse(body);
  const guide = readFileSync(new URL('../../release-notes/README.md', import.meta.url), 'utf8');
  assert.ok(instructions.startsWith(guide), 'a release and a nightly are written by one guide');
  for (const section of ['New', 'Changed for you', 'Fixed']) assert.ok(guide.includes(`**${section}:**`), `the guide says what goes in ${section}`);
  assert.deepEqual({ model, reasoning, store }, { model: 'gpt-6-luna', reasoning: { effort: 'high' }, store: false });
  assert.deepEqual(JSON.parse(input)[1], { commit: b, title: 'feat(app): Do it', text: 'So it does.', phone: true });
});

test('a refusal, a cut-off answer and an error are no answer', async () => {
  const fails = (body, why, ...how) => assert.rejects(ask(found, 'key', openai(body, ...how)), why);
  await fails({ status: 'completed', output: [message({ type: 'refusal', refusal: 'No.' })] }, /refused/);
  await fails({ status: 'incomplete', incomplete_details: { reason: 'max_output_tokens' }, output: [message({ type: 'output_text', text: '{}' })] }, /incomplete: max_output_tokens/);
  await fails({ error: { code: 'project_spend_limit_exceeded', message: 'key sk-1' } }, /^Error: OpenAI answered 429 project_spend_limit_exceeded$/, false, 429);
  await fails({ status: 'completed', output: [] }, SyntaxError);
});

test('a year of commits still fits', () => {
  const many = Array.from({ length: 2000 }, () => commit('a', { subject: 'x'.repeat(300), text: 'x'.repeat(5000) }));
  assert.ok(request(many).input.length < 900_000);
});
