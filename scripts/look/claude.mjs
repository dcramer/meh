import { appendFileSync, cpSync, existsSync, mkdirSync, writeFileSync, readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { createConnection } from 'node:net';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { pawn } from '../../web/conversation/dev/model.ts';
import { beside, escape, leaves, wide } from './escape.mjs';
import { diffs, fix, heardIn, kind, links, long, picture, pushMore, saveHeard, skills, sleep, title } from './pretend.mjs';
import { known, works_on } from './storefront.mjs';

const signs = join(import.meta.dirname, '../../target/ios-uitest/homes');

if (process.argv.includes('--version')) {
  console.log('2.1.0 (Claude Code)');
  process.exit();
}

if (process.argv.slice(2).join(' ') === 'auth login') {
  console.log("Opening browser to sign in…\nIf the browser didn't open, visit: https://claude.ai/oauth/authorize?code=true&state=pretend\n");
  console.log('Paste code here if prompted >');
  const code = await new Promise((done) => createInterface({ input: process.stdin }).once('line', done));
  if (code.trim() === 'wrong') {
    console.log("Couldn't log in: That code wasn't accepted.");
    process.exit(1);
  }
  const own = process.env.CLAUDE_CONFIG_DIR;
  const folder = own ?? join(homedir(), '.claude');
  const emailAddress = code.trim() === 'another' ? 'someone@example.com' : 'you@example.com';
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(own ?? homedir(), '.claude.json'), JSON.stringify({ oauthAccount: { emailAddress } }));
  writeFileSync(join(folder, '.credentials.json'), '{}');
  console.log('Login successful.');
  process.exit();
}

const send = (message) => process.stdout.write(JSON.stringify(message) + '\n');
let next = 0;
const waiting = new Map();
const request = (method, params) =>
  new Promise((resolve, reject) => {
    waiting.set(++next, { resolve, reject });
    send({ id: next, method, params });
  });

import { writeFixture as writeUiKit } from './ui_kit.mjs';
const examples = new URL('../../crates/meh-extensions/examples/', import.meta.url);
const covered = [
  ['calc.py', 40],
  ['totals.py', 92],
  ['report.py', 0],
];
const signIn = `<!doctype html><title>Sign in</title>
  <body style="font:20px system-ui;height:1800px;margin:0;background:linear-gradient(#eef,#fee)">
  <form style="position:absolute;top:240px;left:0;right:0;text-align:center" onsubmit="event.preventDefault();document.title=said.textContent='Hello '+who.value">
    <h1>Calculator</h1><input id="who" placeholder="Your name" style="font:inherit;padding:14px;width:420px">
    <p><select style="font:inherit;padding:10px;margin-right:10px"><option>Personal</option><optgroup label="Teams"><option>Calculators</option><option>Abacus</option></optgroup></select><button style="font:inherit;padding:10px 30px">Sign in</button></p><p id="said"></p></form>`;
let served;
const site = () => {
  served ??= new Promise((resolve) => {
    const page = createServer(({ url }, response) => {
      response.setHeader('content-type', 'text/html');
      if (url === '/sign-in') return response.end(signIn);
      response.end('<!doctype html><title>Calculator</title><body style="font:20px system-ui;padding:40px"><h1>1 + 2 = 3</h1><a href="/more">More</a>');
    });
    page.listen(0, 'localhost', () => resolve(`http://localhost:${page.address().port}/`));
  });
  return served;
};

const folders = new Map();
const doors = new Map();
const packs = new Map();
const given = new Map();
const sessions = new Map();
const heard = new Map();
const stopped = new Set();
const unnamed = new Set();
const left = new Map();
const rounds = new Map();
const tells = new Set();
let made = 0;
let turns = 0;

const server = (run, name, tool, args) =>
  new Promise((resolve, reject) => {
    const { MEH_SOCKET, MEH_KEY } = doors.get(run);
    const params = { name, method: 'tools/call', params: { name: tool, arguments: args } };
    let buf = '';
    const door = createConnection(MEH_SOCKET, () => door.write(JSON.stringify({ key: MEH_KEY, method: 'server', params }) + '\n'));
    door.on('data', (chunk) => {
      buf += String(chunk);
      const nl = buf.indexOf('\n');
      if (nl !== -1) {
        door.end();
        resolve(buf.slice(0, nl));
      }
    });
    door.once('error', reject);
  });

async function turn(run, words, handover) {
  const read = [handover];
  saveHeard(sessions.get(run), handover);
  const message = (message) => send({ method: 'message', params: { run, message: { parent_tool_use_id: null, user_message_uuid: handover, ...message } } });
  const say = async (text) => {
    const id = `msg_${++made}`;
    message({ type: 'stream_event', event: { type: 'message_start', message: { id } } });
    for (const part of text.match(/.{1,6}/gs)) {
      message({ type: 'stream_event', event: { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: part } } });
      await sleep(25);
    }
    message({ type: 'assistant', message: { id, content: [{ type: 'text', text }] } });
  };
  const think = async (ms) => {
    message({ type: 'stream_event', event: { type: 'content_block_start', index: 0, content_block: { type: 'thinking' } } });
    await wait(ms);
  };
  const note = async (text) => {
    const id = `msg_${++made}`;
    const [first] = text.split(' ');
    message({ type: 'stream_event', event: { type: 'message_start', message: { id } } });
    await think(600);
    message({ type: 'stream_event', event: { type: 'content_block_delta', index: 0, delta: { type: 'thinking_delta', thinking: first } } });
    await wait(1200);
    message({ type: 'assistant', message: { id, content: [{ type: 'thinking', thinking: text, signature: 'pretend' }] } });
  };
  const wait = async (ms) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(20)) if (stopped.delete(run)) throw 'stopped';
  };
  const todo = async (...status) => {
    const names = ['Read the code', 'Fix `add`', 'Run the tests'];
    const todos = names.map((content, at) => ({ content, status: status[at], activeForm: content }));
    await step('TodoWrite', { todos }, 'ok', 10);
  };
  const tool = (name, args) => request('tool', { run, name, arguments: args }).catch(console.error);
  const step = async (name, input, content, ms, detail = {}) => {
    const id = `toolu_${++made}`;
    message({ type: 'assistant', message: { id: `msg_${made}`, content: [{ type: 'tool_use', id, name, input }] } });
    await wait(ms);
    const result = { type: 'tool_result', tool_use_id: id, content };
    message({ type: 'user', message: { role: 'user', content: [result] }, tool_use_result: detail });
    await request('tool_done', { run }).catch(console.error);
    for (const late of heard.get(run)?.splice(0) ?? []) {
      read.push(late);
      saveHeard(sessions.get(run), late);
      await hears(late);
    }
  };
  let hears = () => say('Noted. I\'ll keep that in mind.');
  const end = (more) => {
    turns += 1;
    const modelUsage = { 'claude-pretend': { inputTokens: 1200 * turns, outputTokens: 340 * turns, cacheReadInputTokens: 64_230 * turns * (turns + 1), costUSD: 0.04 * turns, contextWindow: 1_000_000 } };
    const usage = { input_tokens: 1200, output_tokens: 340 };
    message({ type: 'system', subtype: 'status', status: 'requesting' });
    message({ type: 'stream_event', event: { type: 'message_start', message: { model: 'claude-pretend', usage: { ...usage, cache_read_input_tokens: 128_460 * turns } } } });
    message({ type: 'stream_event', event: { type: 'message_delta', usage } });
    message({ type: 'result', subtype: 'success', is_error: false, result: 'ok', usage, modelUsage, total_cost_usd: 0.04 * turns, user_message_uuids: read, ...more });
  };

  const what = kind(words);
  try {
    const it = known(words);
    if (it) return await works_on(it, { tool, step, say, end, message, wait, folder: folders.get(run) });
    const [, skill] = /"text":"\/([\w:-]+)/.exec(words) ?? [];
    if (skills(folders.get(run), packs.get(run)).some(({ name }) => name === skill)) await step('Skill', { skill }, `Launching skill: ${skill}`, 300);
    if (/They said (yes|no)|They (signed in to|added a key for)|That request is over/.test(words)) {
      await say(`I heard: ${/They (?:said|signed in|added a key)[^"]*|That request is over[^"]*/.exec(words)[0]}`);
      return end();
    }
    if (/answered your question/.test(words)) {
      await say('On it.');
      await todo('completed', 'in_progress', 'pending');
      fix(folders.get(run));
      await step('Edit', { file_path: 'calc.py', old_string: 'a - b', new_string: 'a + b' }, 'The file calc.py has been updated.', 700);
      await todo('completed', 'completed', 'in_progress');
      await step('Bash', { command: 'python3 -m unittest' }, 'OK', 1000);
      await todo('completed', 'completed', 'completed');
      await say('Done. `add` adds now, and the tests pass.');
      return end();
    }
    const [, secret] = /gave you \w+\. It's in (\/.+?\/secrets\/\w+)/.exec(words) ?? [];
    if (secret) {
      const { length } = readFileSync(secret, 'utf8');
      await step('Bash', { command: `wc -m < ${secret}` }, `${length}`, 700);
      await say(`The key works. It has ${length} characters.`);
      return end();
    }
    if (/doesn't want to give you/.test(words)) {
      await say("Then I'll leave those tests skipped.");
      return end();
    }
    if (/chose to do/.test(words)) {
      await tool('plan_update', { items: [{ content: 'Fix the footer', status: 'in_progress' }], scope: 'new_task' });
      await step('Read', { file_path: 'calc.py' }, 'def add(a, b):\n    return a - b\n', 300);
      await say('The footer stays below the form now.');
      return end();
    }
    if (/were waiting for/.test(words) && rounds.get(run)) {
      rounds.set(run, rounds.get(run) - 1);
      await tool('wait', { for: 'time', minutes: 0.05 });
      await say("I'll look again soon.");
      return end();
    }
    if (/were waiting for/.test(words) && tells.delete(run)) {
      const listed = await tool('thread_list', { scope: 'project' });
      const raw = listed?.content?.[0]?.text ?? '';
      let other;
      try {
        other = JSON.parse(raw)?.threads?.find((t) => /rounds/i.test(t.title ?? ''))?.thread;
      } catch {
        [, other] = /^(\S+) ".*rounds/im.exec(raw) ?? [];
      }
      await tool('thread_send', { thread: other, message: 'The docs are on `main`, so the rest can go ahead. What moved:\n\n- How to add is in `docs/add.md`.\n- Numbers below zero are in `docs/below-zero.md`, with **three** examples.\n\nThe tests have not landed. I would land them first.' });
      await say('The docs say `add` adds. I told the thread that asked.');
      return end();
    }
    if (/were waiting for/.test(words)) {
      await step('Read', { file_path: 'calc.py' }, 'def add(a, b):\n    return a - b\n', 300);
      return end();
    }
    await think(400);
    await say("I'll look at how it's done now.");
    if (what === 'quick') return end();
    if (what === 'fail') return end({ is_error: true, result: 'Overloaded' });
    if (what === 'low' || what === 'out') {
      const [soon, later] = [45, 3 * 24 * 60].map((minutes) => Math.floor(Date.now() / 1000) + minutes * 60);
      const used = (utilization, resetsAt) => ({ utilization, resetsAt });
      const unifiedWindows = {
        five_hour: used(what === 'out' ? 1 : 0.91, soon),
        seven_day: used(0.62, later),
        seven_day_opus: used(0.8, later),
      };
      const status = what === 'out' ? 'rejected' : 'allowed';
      message({ type: 'rate_limit_event', rate_limit_info: { status, rateLimitType: 'five_hour', resetsAt: soon, unifiedWindows } });
      return what === 'out' ? end({ is_error: true, result: 'Limit reached' }) : end();
    }
    if (what === 'wait' && /\bticket\b/i.test(words)) {
      const listed = await tool('event_list', { name: 'ticket.created' });
      const event = JSON.parse(listed.content[0].text).events?.[0];
      if (!event) return end({ is_error: true, result: 'No connector has ticket.created' });
      await tool('wait', { event: { connector: event.connector, name: event.name, arguments: { project: 'web' } } });
      await say("I'll carry on when there's a ticket.");
      return end();
    }
    if (what === 'wait') {
      await tool('wait', { for: 'time', minutes: /\bshort\b/i.test(words) ? 0.1 : 40 });
      await say("I'll carry on when it's over.");
      return end();
    }
    if (what === 'later') {
      const short = /\bshort\b/i.test(words);
      const plans = (...wake_ups) => send({ method: 'wake_ups', params: { run, wake_ups } });
      const at = Date.now() + (short ? 6000 : 40 * 60_000);
      const goesOn = async () => {
        left.delete(run);
        await think(1500);
        await say('The checks passed.');
        plans();
        end();
      };
      const timer = setTimeout(goesOn, at - Date.now());
      left.set(run, { forget: () => clearTimeout(timer) });
      await say("I'll look at the checks again later.");
      plans({ id: 'c1', prompt: 'Look at the checks again', next_fire_at: at });
      return end();
    }
    if (what === 'background' && /\bworkflow\b/i.test(words)) {
      const task_id = 'w1';
      const running = (...tasks) => message({ type: 'system', subtype: 'background_tasks_changed', tasks });
      running({ task_id, task_type: 'local_workflow', description: 'Fix what the review found in calc, each group in its own worktree' });
      const began = Date.now() - 20 * 60_000;
      const agent = (index, phaseIndex, label, state, more) => ({
        type: 'workflow_agent', index, phaseIndex, label, state, model: 'claude-opus-5-5', startedAt: began + index * 60_000,
        promptPreview: `Work on ${label.split(':')[1]} in calc, and test it.`, ...more,
      });
      message({ type: 'system', subtype: 'task_progress', task_id, workflow_progress: [
        ...['Fix', 'Review', 'Land'].map((title, i) => ({ type: 'workflow_phase', index: i + 1, title })),
        ...['totals', 'receipt', 'basket'].map((name, i) => agent(i + 1, 1, `fix:${name}`, 'done', { durationMs: 180_000 })),
        agent(4, 2, 'review:totals', 'progress', { lastToolName: 'Bash', lastToolSummary: 'python3 -m unittest' }),
        agent(5, 2, 'review:receipt', 'progress', { lastToolName: 'Read', lastToolSummary: 'receipt.py' }),
        agent(6, 2, 'review:basket', 'done', { durationMs: 300_000 }),
      ] });
      const forget = () => left.delete(run);
      left.set(run, { forget, stopped: () => [forget(), running()] });
      await say("The fixes are being reviewed. I'll carry on when that's done.");
      return end();
    }
    if (what === 'background') {
      const output = join(homedir(), `${run}.output`);
      writeFileSync(output, '');
      const log = /\bbackground log\b/i.test(words) && join(homedir(), `${run}.log`);
      const command = log ? `python3 -m unittest --verbose > ${log} 2>&1; echo "exit $?"; tail -5 ${log}` : 'python3 -m unittest --verbose';
      const detail = { backgroundTaskId: 'b1', backgroundOutputPath: output };
      await step('Bash', { command, run_in_background: true }, 'Command running in background with ID: b1.', 100, detail);
      let tested = 0;
      const tests = setInterval(() => appendFileSync(log || output, `test_adds_${++tested} (test_calc.Add) ... ok\n`), 1500);
      const runs = (...tasks) => message({ type: 'system', subtype: 'background_tasks_changed', tasks });
      runs({ task_id: 'b1', task_type: 'local_bash', description: log ? command : 'Run the whole test suite' });
      const goesOn = async () => {
        left.get(run)?.forget();
        runs();
        message({ type: 'system', subtype: 'status', status: 'requesting' });
        await think(4000);
        await say('All the tests pass.');
        end({ origin: { kind: 'task-notification' } });
      };
      const [, sign] = /\bbackground until (\d+)/i.exec(words) ?? [];
      const isGiven = () => existsSync(join(signs, sign));
      const timer = sign ? setInterval(() => isGiven() && goesOn(), 100) : setTimeout(goesOn, /\bshort\b/i.test(words) ? 6000 : 600_000);
      const forget = () => [clearTimeout(timer), clearInterval(tests), left.delete(run)];
      left.set(run, { forget, stopped: () => [forget(), runs()] });
      await say("The tests are running. I'll carry on when they finish.");
      return end();
    }
    if (what === 'notes') {
      const [, asked] = /\bnotes (\d+)/i.exec(words) ?? [];
      const isShort = /\bnotes short\b/i.test(words);
      const tell = /\bnotes said\b/i.test(words) ? say : note;
      hears = async (late) => {
        message({ type: 'user', uuid: late, isReplay: true });
        await tell('`add` takes `b` away from `a`, so every total in the basket is too small. I\'m fixing that line, and adding a test for numbers below zero. Two of the 43 tests still fail.');
      };
      if (asked) {
        for (let at = 1; at <= Number(asked); at++) {
          await tell(`Part ${at} of ${asked} is moved to the new totals. Its tests pass, so I'm going on with the next one.`);
          await step('Edit', { file_path: `part_${at}.py`, old_string: 'a - b', new_string: 'a + b' }, 'The file has been updated.', 200);
        }
        await say(`All ${asked} parts use the new totals, and the tests pass.`);
        return end();
      }
      await step('Read', { file_path: 'calc.py' }, 'def add(a, b):\n    return a - b\n', 400);
      await step('Bash', { command: 'python3 -m unittest' }, 'FAILED (failures=2)', 800);
      await tell('Two tests fail, both about totals. I\'m looking at who calls `add` before I change it, since the basket may count on how it works now.');
      await step('Grep', { pattern: 'add\\(' }, 'basket.py:12\nreceipt.py:8', 600);
      await step('Read', { file_path: 'basket.py' }, 'from calc import add\n', isShort ? 400 : 20_000);
      await tell('Only the basket and the receipt call it, and both expect a sum. It\'s safe to fix it in one place.');
      fix(folders.get(run));
      await step('Edit', { file_path: 'calc.py', old_string: 'a - b', new_string: 'a + b' }, 'The file calc.py has been updated.', 600, { structuredPatch: [{ lines: ['-    return a - b', '+    return a + b'] }] });
      await step('Bash', { command: 'python3 -m unittest --verbose' }, 'OK', isShort ? 600 : 25_000);
      await tell('All 43 tests pass now. Last, I\'m checking that a receipt shows the right total.');
      await step('Bash', { command: 'python3 receipt.py' }, 'Total 7', 900);
      if (/\bnotes reply\b/i.test(words)) await tool('user_reply', { message: '`add` **adds** now, and all 43 tests pass.' });
      await say('`add` adds now, and all 43 tests pass. The basket and the receipt show the right totals.\n\nI also added a test for numbers below zero, which nothing covered before.');
      return end();
    }
    if (what === 'reply') {
      await step('Read', { file_path: 'calc.py' }, 'def add(a, b):\n    return a - b\n', 300);
      await tool('user_reply', { message: '`add` **subtracts**. It takes `b` away from `a`, so `add(1, 2)` gives -1.' });
      await say('I told the person what I found, and nothing is left to do.');
      return end();
    }
    if (what === 'pull') {
      fix(folders.get(run));
      await step('Edit', { file_path: 'calc.py', old_string: 'a - b', new_string: 'a + b' }, 'The file calc.py has been updated.', 300);
      const said = await tool('pr_open', { title: 'Make add add', body: `It took one number away from the other. Asked for: ${words}`, draft: /\bdraft\b/i.test(words) });
      const [, all] = /\bpull (\d+)/i.exec(words) ?? [];
      if (all) pushMore(folders.get(run), Number(all));
      await say(!said || said.isError ? "I couldn't open a pull request." : all ? `I've opened ${all} pull requests.` : "I've opened a pull request.");
      return end();
    }
    if (what === 'split') {
      await tool('thread_start', { title: 'Look for other callers', prompt: 'A slow look at who calls add' });
      await tool('thread_start', { title: 'Check the docs', prompt: 'A quick look at the docs' });
      await tool('thread_start', { title: 'Write a test for numbers below zero', prompt: 'Test add with numbers below zero' });
      await say('Three subthreads are on it.');
      return end();
    }
    if (what === 'adopt') {
      const listed = await tool('thread_list', { scope: 'project' });
      const raw = listed.content[0].text;
      let thread;
      try {
        thread = JSON.parse(raw)?.threads?.[0]?.thread;
      } catch {
        [thread] = raw.split(' ');
      }
      const { content } = await tool('thread_adopt', { thread });
      await say(content.map(({ text }) => text).join('\n'));
      return end();
    }
    if (what === 'across') {
      const [, project] = /across\s+([\w.-]+)/i.exec(words) ?? [];
      await tool('thread_start', { title: 'Check the docs', prompt: 'A slow look at the docs' });
      await tool('thread_start', { title: 'Show the new totals', prompt: 'A slow look at the totals', project });
      await tool('thread_start', { title: 'Ask which currency to show', prompt: 'Which currency do we use?', project });
      await say(`Three subthreads are on it, two of them in ${project}.`);
      return end();
    }
    if (what === 'elsewhere') {
      const [, on] = /elsewhere\s+([\w.-]+)/i.exec(words) ?? [, 'anywhere'];
      const { content } = await tool('thread_start', { title: `Look at it on ${on}`, prompt: 'A quick look there', on });
      await say(content.map(({ text }) => text).join('\n'));
      return end();
    }
    if (what === 'secret') {
      const [, minutes] = /secret (\d+)/i.exec(words) ?? [];
      await say('The tests are written. They need a key before I can run them.');
      await tool('user_secret', { name: 'STRIPE_TEST_KEY', why: "The checkout tests run against Stripe's sandbox. A test key from its dashboard is enough.", ...(minutes && { minutes: Number(minutes) }) });
      return end();
    }
    if (what === 'offer') {
      await tool('thread_suggest', { title: 'Fix the footer on phones', prompt: 'A quick look at the footer', subthread: false, ask: true });
      return end();
    }
    if (what === 'suggest') {
      const items = ['Read the code', 'Run the tests'].map((content, at) => ({ content, status: at ? 'pending' : 'in_progress' }));
      await tool('plan_update', { items, scope: 'first_task' });
      await tool('thread_suggest', { title: 'Delete the unused legacy module', why: 'Nothing has imported `legacy` since March. The thread would delete it and its tests.', prompt: 'A quick look at legacy', subthread: false });
      await step('Read', { file_path: 'calc.py' }, 'def add(a, b):\n    return a - b\n', 300);
      await tool('plan_update', { advance: true });
      await tool('thread_suggest', { title: 'Update the docs', why: 'They still say `add` subtracts.', prompt: 'A quick look at the docs', subthread: true });
      await step('Bash', { command: 'python3 -m unittest' }, 'OK', 300);
      await say('`add` works, and its tests pass.');
      return end();
    }
    if (what === 'rounds') {
      rounds.set(run, 8);
      await tool('thread_start', { title: 'Check the docs', prompt: 'It tells the thread that asked' });
      await tool('wait', { for: 'time', minutes: 0.05 });
      await say("A subthread is on it. I'll look again soon.");
      return end();
    }
    if (what === 'tells') {
      tells.add(run);
      await tool('wait', { for: 'time', minutes: 0.6 });
      await say("I'll look once the docs are built.");
      return end();
    }
    if (what === 'panel') {
      const here = folders.get(run);
      const isUiKit = words.toLowerCase().includes('ui-kit');
      const which = isUiKit
        ? 'ui-kit'
        : ['leftovers', 'progress', 'hours'].find((name) => words.toLowerCase().includes(name)) ?? 'coverage';
      const told = async () => {
        const { content, isError } = await tool('extension_try', { folder: `panels/${which}` });
        return `${isError ? 'It said this is wrong' : 'It said'}:\n\n\`\`\`\n${content.map(({ text }) => text).join('\n')}\n\`\`\``;
      };
      if (isUiKit) {
        writeUiKit(join(here, 'panels', which));
        await say(await told());
        return end();
      }
      await say(await told());
      fix(here);
      writeFileSync(join(here, 'totals.py'), 'def total(all):\n    print(all)  # TODO: remove\n    return sum(all)\n');
      writeFileSync(join(here, 'report.py'), 'def report():\n    breakpoint()\n    return "42"\n');
      mkdirSync(join(here, 'coverage'), { recursive: true });
      writeFileSync(join(here, 'coverage/lcov.info'), covered.map(([path, hit]) => `SF:${path}\nLF:100\nLH:${hit}\nend_of_record\n`).join(''));
      cpSync(new URL(which, examples), join(here, 'panels', which), { recursive: true });
      if (words.includes('tools')) {
        cpSync(new URL('covered.mjs', import.meta.url), join(here, 'panels', which, 'covered.mjs'));
        const covered = { command: 'node', args: ['${PLUGIN_ROOT}/covered.mjs'] };
        writeFileSync(join(here, 'panels', which, 'mcp.json'), JSON.stringify({ mcpServers: { covered } }));
      }
      await say(await told());
      return end();
    }
    if (/came with this message/.test(words)) {
      await say('The log says that `add` subtracts.');
      return end();
    }
    if (what === 'sees') {
      const panel = /\bsees ([\w ]+)/i.exec(words)?.[1];
      const { content } = await (panel ? tool('panel_read', { panel }) : tool('panel_list', {}));
      const said = content.map((it) => it.text ?? `A picture, ${it.mimeType}`).join('\n');
      await say(`\`\`\`\n${said}\n\`\`\``);
      return end();
    }
    if (what === 'gives') {
      const here = folders.get(run);
      writeFileSync(join(here, 'failures.log'), 'add(1, 2) gave -1\nadd(2, 2) gave 0\n');
      writeFileSync(join(here, 'calc.bin'), Buffer.alloc(2_400_000));
      const { content } = await tool('thread_start', { title: 'Find why add fails', prompt: 'Look at the log', files: ['failures.log'] });
      let thread;
      try {
        thread = JSON.parse(content[0].text)?.thread;
      } catch {
        [, thread] = /" as (\S+)\./.exec(content[0].text) ?? [];
      }
      await tool('thread_send', { thread, message: 'This is the build that fails.', files: ['calc.bin', 'failures.log'] });
      await say(content.map(({ text }) => text).join('\n'));
      return end();
    }
    if (what === 'nest') {
      await tool('thread_start', { title: 'Fix who calls add', prompt: 'Split the callers of add' });
      await tool('thread_start', { title: 'Look for other bugs', prompt: 'A slow look at the rest' });
      await say('Two subthreads are on it.');
      return end();
    }
    if (what === 'long') {
      for (const text of long) {
        await step('Read', { file_path: 'calc.py' }, 'def add(a, b):\n    return a - b\n', 100);
        await say(text);
      }
      return end();
    }
    if (what === 'busy') {
      for (let at = 1; at <= 900; at++) await step('Read', { file_path: `part-${at}.py` }, 'x = 1\n', 200);
      return end();
    }
    if (what === 'diffs') {
      await say(diffs(folders.get(run)));
      return end();
    }
    if (what === 'links') {
      await say(links(folders.get(run), words));
      return end();
    }
    if (what === 'artifact') {
      const promptText = (() => {
        try {
          return JSON.parse(words).map((p) => p.text ?? '').join('\n');
        } catch {
          return words;
        }
      })();
      const mcpItems = (parsed) =>
        parsed?.ok?.result?.content ?? parsed?.ok?.content ?? parsed?.result?.content ?? [];
      if (/\binspect\b/.test(promptText)) {
        const match = /artifact "([^"]+)" \(([0-9A-Z]{26})\)/.exec(promptText);
        if (!match) {
          await say(`No ambient artifact note arrived in the prompt.`);
          return end();
        }
        const [, artName, artId] = match;
        const raw = await server(run, 'meh_artifacts', 'artifact_eval', {
          id: artId,
          screenshot: true,
          script: 'return { title: document.querySelector("h2")?.textContent, view: meh.view.get() };',
        });
        const parsed = JSON.parse(raw);
        const items = mcpItems(parsed);
        const text = (items.find((c) => c.type === 'text')?.text ?? raw).slice(0, 200);
        const hasImage = Boolean(items.some((c) => c.type === 'image'));
        await say(`Saw ambient "${artName}". screenshot=${hasImage}. ${text}`);
        return end();
      }
      if (/\bupdate\b/.test(promptText)) {
        const listed = JSON.parse(await server(run, 'meh_artifacts', 'artifact_list', {}));
        const items = mcpItems(listed);
        const body = JSON.parse(items[0]?.text ?? '{}');
        const first = body?.artifacts?.[0];
        if (!first?.id) {
          await say(`No artifact found to update.`);
          return end();
        }
        const edited = JSON.parse(await server(run, 'meh_artifacts', 'artifact_edit', {
          id: first.id,
          expected_version: first.latest_version,
          note: 'Highlight sector 35',
          edits: [{ old: 'Sector 35 · v1', new: 'Sector 35 · v2 (updated)' }],
        }));
        if (edited?.error || edited?.ok?.result?.isError) {
          await say(`Edit error: ${JSON.stringify(edited).slice(0, 180)}`);
        } else {
          await say('Updated City Map to v2.');
        }
        return end();
      }
      const html = `<!doctype html><html><head><meta charset="utf-8"><style>
        body { margin: 0; padding: 16px; font: 14px/1.4 system-ui, sans-serif; background: #141916; color: #e6efe8; }
        .card { border: 1px solid #2a3a30; border-radius: 10px; padding: 14px; background: #1b241f; }
        .grid { display: grid; grid-template-columns: repeat(4, 1fr); gap: 8px; margin: 12px 0; }
        .tile { height: 56px; border-radius: 6px; background: #264830; display: grid; place-items: center; font-weight: 600; }
        .tile.focus { background: #2f7a44; outline: 2px solid #8be39f; }
        form { display: flex; gap: 8px; margin-top: 12px; }
        input { flex: 1; padding: 6px 8px; border-radius: 6px; border: 1px solid #35503e; background: #101613; color: inherit; }
        button { padding: 6px 10px; border-radius: 6px; border: 1px solid #3c6148; background: #24382c; color: inherit; cursor: pointer; }
      </style></head><body><div class="card">
        <h2>Sector 35 · v1</h2>
        <div class="grid"><div class="tile">32</div><div class="tile">33</div><div class="tile focus">35</div><div class="tile">36</div></div>
        <form id="note-form"><input id="note-input" placeholder="Tile note" value="Clay pit"><button type="submit">Save note</button><button type="button" id="ext-link">Open wiki</button></form>
        <p id="status">Ready</p>
      </div><script>
        if (!meh.view.get()) meh.view.set({ sector: 35, zoom: 4, from: 'v1' });
        document.getElementById('note-form').addEventListener('submit', (e) => {
          e.preventDefault();
          const v = document.getElementById('note-input').value;
          document.getElementById('status').textContent = 'Saved: ' + v;
          meh.view.set({ sector: 35, zoom: 4, note: v });
        });
        document.getElementById('ext-link').addEventListener('click', () => {
          meh.openLink('https://example.com/sector-35').catch(() => {});
        });
      </script></body></html>`;
      const created = JSON.parse(await server(run, 'meh_artifacts', 'artifact_create', {
        name: 'Songs of Syx — Megacity Map',
        icon: 'map',
        html,
        initial_state: { built: [35] },
      }));
      if (created?.error || created?.result?.isError) {
        await say(`Artifact create error: ${JSON.stringify(created)}`);
      } else {
        await say('Published Songs of Syx — Megacity Map.');
      }
      return end();
    }
    if (what === 'show') {
      await tool('html_show', { title: 'Who calls add', html: '<table><tr><th>File<th>Calls<tr><td>totals.py<td>3<tr><td>report.py<td>1</table>' });
      const drawing = `<!doctype html><style>svg { width: 100%; } p { margin: 12px 0; }</style>
        <svg viewBox="0 0 320 120"><circle cx="100" cy="60" r="50" fill="var(--series-1)"/><circle cx="210" cy="60" r="50" fill="var(--series-2)"/></svg>
        <p>Two numbers go in. One comes out.</p>
        <button onclick="this.insertAdjacentHTML('beforebegin', '<p>2 + 3 = 5</p>')">Add</button>`;
      await tool('html_show', { title: 'How it adds', html: drawing });
      await tool('page_open', { url: await site(), title: 'Calculator' });
      await say('The page is up.');
      return end();
    }
    if (what === 'wide') {
      await tool('html_show', { title: 'A wide table', html: wide });
      return end();
    }
    if (what === 'mocks') {
      await tool('html_show', { title: 'A slider', html: `<label>Sum <input type="range" oninput="rows.innerHTML = '<p>Row</p>'.repeat(this.value / 8)"></label><div id="rows"></div>` });
      const phone = '<div style="width:300px;height:460px;padding:24px;border-radius:26px;background:var(--ink)">Add two numbers</div>';
      const mocks = `<button>A</button> <button>B</button><p>The answer goes under the numbers.</p><div style="display:flex;flex-wrap:wrap;gap:16px">${phone}${phone}</div>`;
      await tool('html_show', { title: 'Calculator on a phone', html: mocks });
      await tool('user_ask', { question: 'Which one should I build?', choices: ['A. The answer on top', 'B. The answer below'], pick: 2 });
      await say("I'd build B. Nothing is built yet.");
      return end();
    }
    if (what === 'browser') {
      if (/\bshut\b/.test(words)) {
        await server(run, 'browser', 'browser_tabs', { action: 'close', index: 0 });
        await say('I closed the first page.');
        return end();
      }
      await server(run, 'browser', 'browser_navigate', { url: `${await site()}sign-in` });
      if (/\btwo\b/.test(words)) {
        await server(run, 'browser', 'browser_tabs', { action: 'new' });
        await server(run, 'browser', 'browser_navigate', { url: await site() });
      }
      if (/\bused\b/.test(words)) {
        const uses = `async (page) => {
          for (const part of ['input', 'select', 'button', 'h1', 'input', 'button']) {
            await page.waitForTimeout(1500);
            await page.locator(part).first().click();
          }
        }`;
        await server(run, 'browser', 'browser_run_code_unsafe', { code: uses });
      }
      if (/\bbrief\b/.test(words)) {
        await think(15_000);
        await server(run, 'browser', 'browser_tabs', { action: 'close', index: 0 });
      }
      await say('The page is open. Sign in there, and I will carry on.');
      return end();
    }
    if (what === 'blender') {
      await server(run, 'blender', 'blender_open', { file: 'rocket.blend' });
      const parts = ['cylinder_add(radius=0.6, depth=3', 'cone_add(radius1=0.6, depth=1.2', 'cube_add(size=0.9'];
      for (const [at, part] of parts.entries()) {
        const code = `import bpy\nbpy.ops.mesh.primitive_${part}, location=(0, 0, ${[0, 2.1, -1.4][at]}))\nbpy.context.object.name = "${['Body', 'Nose', 'Fins'][at]}"`;
        await server(run, 'blender', 'execute_blender_code', { code });
      }
      await server(run, 'blender', 'blender_look', {});
      await server(run, 'blender', 'blender_show', {});
      await say('The rocket stands. Turn it around, or click a part to talk about it.');
      return end();
    }
    if (what === 'phone') {
      await server(run, 'ios_simulator', 'open', {});
      await say('The phone is on. Try it.');
      return end();
    }
    if (what === 'tools') {
      const names = given.get(run);
      const started = `I started with ${names.length ? names.join(', ') : 'no servers but meh'}.`;
      const called = /\bcall\b/.test(words) && (await server(run, 'covered', 'covered', {}));
      await say(called ? `${started}\n\n\`\`\`\n${called}\n\`\`\`` : started);
      return end();
    }
    if (what === 'connector') {
      const of = words.match(/\bof (\w+)/)?.[1] ?? 'tickets';
      const calls = (name, args) => server(run, of, name, args);
      if (of === 'sentry') await calls('search_issues', { query: 'is:unresolved' });
      else await calls('show_ticket', { number: '12' });
      return end();
    }
    if (what === 'wants') {
      for (const skill of words.split(/\bwants\b/i)[1].match(/[\w:./-]+/g) ?? []) await say(`${JSON.stringify(await tool('skill_load', { skill }))}\n\n`);
      return end();
    }
    if (what === 'install' || what === 'connects') {
      const told = async (name, args) => {
        const { content, isError } = await tool(name, args);
        return `${isError ? 'It said this is wrong' : 'It said'}:\n\n\`\`\`\n${content.map(({ text }) => text).join('\n')}\n\`\`\`\n\n`;
      };
      const asks = async (about, change, values) => {
        if (Object.values(values).every((value) => !value)) return await say(await told('settings_read', { about }));
        await say(await told('settings_change', { change, with: values }));
      };
      if (what === 'install') {
        const [, extension, repository] = words.match(/\binstall\b(?: (?!from\b)([\w-]+))?(?: from ([\w./-]+))?/i) ?? [];
        await asks('extensions', 'extension_install', { extension, repository });
      } else {
        const [, address, name] = words.match(/\bconnects\b(?: (\w+:\/\/[^\s"\\]+)| ([\w-]+))?/i) ?? [];
        await asks('connectors', 'connector_add', { address, name });
      }
      return end();
    }
    if (what === 'escape') {
      const [tcp, udp] = words.match(/\d+/g) ?? [9, 9];
      await tool('html_show', { title: 'Ways out', html: escape(tcp, udp) });
      return end();
    }
    if (what === 'leaves') {
      await tool('html_show', { title: 'Beside', html: beside });
      await tool('html_show', { title: 'Leaves', html: leaves });
      return end();
    }
    if (what === 'pictures') {
      await say("I'll look at the first ones.");
      const count = Number(words.match(/\d+/)?.[0] ?? 7);
      const files = Array.from({ length: count }, (_, at) => `screen-${at + 1}.png`);
      for (const [at, file] of files.entries()) {
        const data = picture(at + 1);
        writeFileSync(join(folders.get(run), file), Buffer.from(data, 'base64'));
        if (at < 7) await step('Read', { file_path: file }, [{ type: 'image', source: { type: 'base64', media_type: 'image/png', data } }], 50);
      }
      for (let at = 0; at < count; at += 7) await tool('image_show', { files: files.slice(at, at + 7) });
      await say('They all look right.');
      return end();
    }
    if (what === 'models') {
      const files = { 'pawn.glb': pawn(), 'pawn-jumping.glb': pawn({ moves: true }) };
      for (const [file, data] of Object.entries(files)) writeFileSync(join(folders.get(run), file), Buffer.from(data, 'base64'));
      await tool('image_show', { files: Object.keys(files) });
      await say('Press one to turn it. The second one jumps.');
      return end();
    }
    if (what === 'huge') {
      for (let at = 1; at <= 300; at++) {
        const data = at % 5 ? null : picture(at / 5);
        const seen = data && [{ type: 'image', source: { type: 'base64', media_type: 'image/png', data } }];
        await step('Read', { file_path: data ? `screen-${at}.png` : `part-${at}.py` }, seen ?? 'x = 1\n'.repeat(40), 5);
        if (at % 5 === 0) await say(`That was part ${at}.`);
      }
      return end();
    }
    await todo('in_progress', 'pending', 'pending');
    await step('Read', { file_path: 'calc.py' }, 'def add(a, b):\n    return a - b\n', 500);
    await step('Bash', { command: 'python3 -m unittest' }, 'FAILED (failures=1)', what === 'slow' ? 600_000 : 1000);
    await say('`add` subtracts. I can fix it in place or write it again.');
    await tool('user_ask', { question: 'Should I fix `add` in place?', choices: ['Fix it in place', 'Write it again'], pick: 1 });
    if (what === 'meanwhile') await step('Bash', { command: 'python3 -m unittest --verbose' }, 'FAILED (failures=1)', 15_000);
    await say("I'd fix it in place, since only one character is wrong. Nothing has changed yet.");
    end();
  } catch (cause) {
    if (cause !== 'stopped') throw cause;
    end({ subtype: 'error_during_execution', is_error: true });
  }
}

const every = ['low', 'medium', 'high', 'xhigh', 'max'];
const model = (value, displayName, description, supportedEffortLevels = every) => ({
  value, displayName, description, ...(supportedEffortLevels.length && { supportsEffort: true, supportedEffortLevels }),
});
const [complex, simple, tough] = ['For complex work and everyday tasks', 'Most efficient for simpler tasks', 'For your toughest challenges'];
const lacks = join(homedir(), '.claude/lacks');
const lacking = existsSync(lacks) ? readFileSync(lacks, 'utf8').split(',') : [];
const models = [
  model('default', 'Opus 5.5', complex),
  model('fable', 'Fable 5.2', tough),
  model('sonnet', 'Sonnet 5.5', simple),
  model('haiku', 'Haiku 5.5', 'Fastest for quick answers', []),
  model('claude-sonnet-5', 'Sonnet 5', simple),
  model('claude-opus-5', 'Opus 5', complex),
  model('claude-fable-5', 'Fable 5', tough),
  model('claude-opus-4-8', 'Opus 4.8', complex),
  model('claude-opus-4-7', 'Opus 4.7', complex, every.slice(0, 3)),
  model('claude-sonnet-4-6', 'Sonnet 4.6', simple, every.slice(0, 3)),
  model('claude-opus-4-6', 'Opus 4.6', complex, every.slice(0, 3)),
  model('claude-opus-4-5', 'Opus 4.5', complex, every.slice(0, 3)),
  model('claude-haiku-4-5', 'Haiku 4.5', 'Fastest for quick answers', []),
].filter(({ value }) => !lacking.includes(value) && !lacking.includes('all'));

const methods = {
  start({ run, folder, title, env, skills, servers, session, resume }) {
    sessions.set(run, session ?? resume);
    folders.set(run, folder);
    packs.set(run, skills);
    given.set(run, servers);
    doors.set(run, env);
    if (!title) unnamed.add(run);
    return {};
  },
  what_it_heard({ session, handovers }) {
    const has = heardIn(session)?.filter((handover) => handovers.includes(handover));
    return { has: has ?? null, would_show_the_rest: true };
  },
  send({ run, handover, content }) {
    stopped.delete(run);
    if (unnamed.delete(run)) {
      const asked = content.map((part) => part.text ?? '').join('\n');
      send({ method: 'title', params: { run, title: title(`<asked>\n${asked}\n</asked>`) } });
    }
    turn(run, JSON.stringify(content), handover);
    return {};
  },
  steer({ run, handover }) {
    heard.set(run, [...(heard.get(run) ?? []), handover]);
    return {};
  },
  give_back({ run, handover }) {
    const unread = heard.get(run) ?? [];
    heard.set(run, unread.filter((one) => one !== handover));
    return { is_back: unread.includes(handover) };
  },
  interrupt({ run }) {
    stopped.add(run);
    return {};
  },
  stop({ run }) {
    stopped.add(run);
    heard.delete(run);
    left.get(run)?.forget();
    return {};
  },
  stop_task({ run }) {
    left.get(run)?.stopped?.();
    return {};
  },
  skills: ({ run }) => ({ skills: skills(folders.get(run), packs.get(run)) }),
  inspect: (params) => ({ account: whoSignedIn(params.config_dir), models }),
};

function whoSignedIn(own) {
  if (!existsSync(join(own ?? join(homedir(), '.claude'), '.credentials.json'))) return {};
  const about = join(own ?? homedir(), '.claude.json');
  const its = existsSync(about) ? JSON.parse(readFileSync(about, 'utf8')).oauthAccount : undefined;
  return { email: its?.emailAddress ?? 'you@example.com', subscriptionType: 'max' };
}

createInterface({ input: process.stdin })
  .on('line', async (line) => {
    const { id, method, params, result, error } = JSON.parse(line);
    if (!method) {
      const call = waiting.get(id);
      waiting.delete(id);
      return error ? call?.reject(new Error(error.message)) : call?.resolve(result);
    }
    try {
      send({ id, result: await methods[method](params) });
    } catch (cause) {
      send({ id, error: { message: cause.message } });
    }
  })
  .on('close', () => process.exit(0));
