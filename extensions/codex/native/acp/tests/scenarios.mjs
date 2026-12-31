import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const inOrder = (...all) => ({ number }) => all[Math.min(number, all.length) - 1];
const run = (cmd, more = {}) => ['exec_command', { cmd, ...more }];
const patch = (...lines) => run(`apply_patch <<'EOF'\n*** Begin Patch\n${lines.join('\n')}\n*** End Patch\nEOF`);
const calc = (folder) => writeFileSync(join(folder, 'calc.py'), 'def add(a, b):\n    return a - b\n');
const isHelper = ({ all }) => all.includes('Look around');
const NEW_HELPERS = ['features.multi_agent_v2=true'];
const PLANS = ['tools.update_plan=true'];
const ASKS = ['features.default_mode_request_user_input=true'];
const ASTRA = 'gpt-6.3-astra';
const js = (input) => ({ code: input });
const at = Math.floor(Date.now() / 1000) + 5 * 24 * 3600;
const limits = (primary, secondary) => ({
  'x-codex-primary-used-percent': `${primary}`, 'x-codex-primary-window-minutes': '300', 'x-codex-primary-reset-at': `${at}`,
  'x-codex-secondary-used-percent': `${secondary}`, 'x-codex-secondary-window-minutes': '10080', 'x-codex-secondary-reset-at': `${at + 9}`,
});
const one = (text = 'Go') => async (meh) => {
  const over = meh.ends();
  await meh.send('h-1', text);
  await over;
};
const helper = ({ params }, id) => params.threadId !== id;

const spawns = (does) => (asked, heard) => {
  if (isHelper(asked) && !asked.all.includes('Begin it')) return does.helper(asked);
  const own = heard.filter((it) => it.all.includes('Begin it')).length;
  return does.main[Math.min(own, does.main.length) - 1];
};

export const SCENARIOS = {
  text_and_reasoning: {
    mind: inOrder(
      { thinks: ['**Reading the question**\n\nI should look ', 'at both sides first.'], says: ['Both ', 'are ', 'fine.'] },
      { says: 'And again.' },
    ),
    async plays(meh) {
      for (const [handover, text] of [['h-1', 'Which one?'], ['h-2', 'And now?']]) {
        const over = meh.ends();
        await meh.send(handover, text);
        await over;
      }
    },
  },
  commands: {
    folder: calc,
    mind: inOrder(
      { says: 'I look first.', uses: [run('cat calc.py')] },
      { uses: [run('rg add calc.py'), run('ls')] },
      { uses: [run('echo hi && exit 3')] },
      { uses: [run('cat calc.py; echo done')] },
      { says: 'Done.' },
    ),
    plays: one(),
  },
  file_changes: {
    folder: calc,
    mind: inOrder(
      { uses: [patch('*** Update File: calc.py', '@@', ' def add(a, b):', '-    return a - b', '+    return a + b')] },
      { uses: [patch('*** Add File: new.txt', '+one', '+two', '*** Update File: calc.py', '*** Move to: sum.py', '@@', '-def add(a, b):', '+def sum(a, b):')] },
      { uses: [patch('*** Delete File: new.txt')] },
      { uses: [patch('*** Update File: missing.py', '@@', '-x', '+y')] },
      { says: 'Done.' },
    ),
    plays: one(),
  },
  mcp: {
    servers: ['linear'],
    mind: inOrder(
      { uses: [['mcp__linear__find', { query: 'login' }]] },
      { uses: [['mcp__linear__table', {}], ['mcp__linear__picture', {}]] },
      { uses: [['mcp__linear__fails', { query: 'x' }]] },
      { says: 'Done.' },
    ),
    plays: one(),
  },
  plan: {
    settings: PLANS,
    mind: inOrder(
      { uses: [['update_plan', { plan: [{ step: 'Look', status: 'in_progress' }, { step: 'Fix', status: 'pending' }] }]] },
      { uses: [['update_plan', { plan: [{ step: 'Look', status: 'completed' }, { step: 'Fix', status: 'in_progress' }] }]] },
      { says: 'Done.' },
    ),
    plays: one(),
  },
  code_mode: {
    model: ASTRA,
    folder: calc,
    servers: ['linear'],
    mind: inOrder(
      js('const a = await tools.exec_command({ cmd: "cat calc.py" }); await tools.exec_command({ cmd: "echo hi" }); text(a.output);'),
      js('await tools.apply_patch("*** Begin Patch\\n*** Update File: calc.py\\n@@\\n-    return a - b\\n+    return a + b\\n*** End Patch"); text("ok");'),
      js('const found = await tools.mcp__linear__find({ query: "login" }); text(found);'),
      { says: 'Done.' },
    ),
    plays: one(),
  },
  asks_without_waiting: {
    model: ASTRA,
    mind: inOrder(
      { uses: [['functions__request_user_input_async', { questions: [{ title: 'Which port?', options: ['7433', '8080'] }, { title: 'Anything else?' }] }]] },
      { says: 'I go on with 7433.' },
    ),
    plays: one(),
  },
  helper: {
    mind: spawns({
      main: [
        { uses: [['multi_agent_v1__spawn_agent', { message: 'Look around in the folder' }]] },
        { uses: [run('sleep 1.5')] },
        { says: 'It is done.' },
      ],
      helper: ({ all }) => (all.includes('function_call_output') ? { says: 'Nothing here.' } : { uses: [run('ls')], usage: [50, 10, 3] }),
    }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Begin it');
      await over;
      await meh.pause(500);
    },
  },
  helper_outlives_the_turn: {
    mind: spawns({
      main: [
        { uses: [['multi_agent_v1__spawn_agent', { message: 'Look around in the folder' }]] },
        { says: 'It goes on by itself.' },
      ],
      helper: ({ all }) => (all.includes('function_call_output') ? { says: 'Nothing here.' } : { uses: [run('sleep 2')] }),
    }),
    async plays(meh) {
      const over = meh.ends();
      const done = meh.says('turn/completed', (params) => params.threadId !== meh.thread);
      await meh.send('h-1', 'Begin it');
      await over;
      await done;
    },
  },
  helper_is_stopped: {
    mind: spawns({
      main: [
        { uses: [['multi_agent_v1__spawn_agent', { message: 'Look around in the folder' }]] },
        { says: 'It goes on by itself.' },
      ],
      helper: () => ({ uses: [run('sleep 20', { yield_time_ms: 20000 })] }),
    }),
    async plays(meh) {
      const over = meh.ends();
      const began = meh.says('turn/started', (params) => params.threadId !== meh.thread);
      const runs = meh.says('item/started', (params) => params.threadId !== meh.thread && params.item.type === 'commandExecution');
      await meh.send('h-1', 'Begin it');
      const { params } = await began;
      await over;
      await runs;
      const done = meh.says('turn/completed', (its) => its.threadId === params.threadId);
      await meh.interrupt_helper(params.threadId, params.turn.id);
      await done;
    },
  },
  helper_of_the_new_kind: {
    settings: NEW_HELPERS,
    mind: spawns({
      main: [
        { uses: [['collaboration__spawn_agent', { task_name: 'look_around', message: 'Look around in the folder', fork_turns: 'none' }]] },
        { uses: [run('sleep 1.5')] },
        { says: 'It is done.' },
      ],
      helper: ({ all }) => (all.includes('function_call_output') ? { says: 'Nothing here.' } : { uses: [run('ls')] }),
    }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Begin it');
      await over;
      await meh.pause(700);
    },
  },
  background_terminal: {
    mind: inOrder(
      { uses: [run('for i in 1 2 3 4; do echo line $i; sleep 1; done', { yield_time_ms: 300 })] },
      { says: 'It runs.' },
    ),
    async plays(meh) {
      const over = meh.ends();
      const done = meh.says('item/completed', ({ item }) => item.type === 'commandExecution');
      await meh.send('h-1', 'Run it');
      await over;
      await done;
    },
  },
  background_terminal_is_stopped: {
    mind: inOrder(
      { uses: [run('echo up; sleep 30', { yield_time_ms: 300 })] },
      { says: 'It runs.' },
    ),
    async plays(meh) {
      const over = meh.ends();
      const began = meh.says('item/started', ({ item }) => item.type === 'commandExecution');
      const done = meh.says('item/completed', ({ item }) => item.type === 'commandExecution');
      await meh.send('h-1', 'Run it');
      const { params: { item } } = await began;
      await over;
      await meh.pause(2500);
      await meh.terminate(item.id, item.processId);
      await done;
    },
  },
  question: {
    settings: ASKS,
    mind: inOrder(
      { uses: [['message_user__request_user_input', { questions: [
        { id: 'port', header: 'Port', question: 'Which port?', options: [{ label: '7433 (Recommended)', description: 'It is free' }, { label: '8080', description: 'Usual' }] },
        { id: 'name', header: 'Name', question: 'Which name?', options: [{ label: 'meh', description: 'Short' }, { label: 'other', description: 'Long' }] },
      ] }]] },
      { says: 'Thanks.' },
    ),
    async plays(meh) {
      const over = meh.ends();
      const asks = meh.says('item/tool/requestUserInput');
      await meh.send('h-1', 'Ask me');
      const request = await asks;
      await meh.pause(100);
      meh.answers('8080');
      await meh.pause(100);
      meh.answers('Something else', request, { answers: { port: { answers: ['8080'] }, name: { answers: ['Something else'] } } });
      await over;
    },
  },
  question_is_interrupted: {
    settings: ASKS,
    mind: inOrder({ uses: [['message_user__request_user_input', { questions: [
      { id: 'port', header: 'Port', question: 'Which port?', options: [{ label: '7433', description: 'It is free' }, { label: '8080', description: 'Usual' }] },
    ] }]] }),
    async plays(meh) {
      const over = meh.ends();
      const asks = meh.says('item/tool/requestUserInput');
      await meh.send('h-1', 'Ask me');
      await asks;
      await meh.pause(100);
      await meh.interrupt();
      await over;
    },
  },
  form: {
    policy: 'on-request',
    servers: ['linear'],
    mind: inOrder({ uses: [['mcp__linear__asks', {}]] }, { uses: [['mcp__linear__asks_a_number', {}]] }, { says: 'Thanks.' }),
    async plays(meh) {
      const over = meh.ends();
      let asks = meh.says('mcpServer/elicitation/request');
      await meh.send('h-1', 'Ask me');
      let request = await asks;
      await meh.pause(100);
      meh.answers('staging');
      await meh.pause(100);
      asks = meh.says('mcpServer/elicitation/request');
      meh.answers('Skip', request, { action: 'accept', content: { place: 'staging' }, _meta: null });
      request = await asks;
      await meh.pause(100);
      meh.answers('9');
      await meh.pause(100);
      meh.answers('3', request, { action: 'accept', content: { count: 3 }, _meta: null });
      await over;
    },
  },
  form_is_dismissed: {
    policy: 'on-request',
    servers: ['linear'],
    mind: inOrder({ uses: [['mcp__linear__asks', {}]] }, { says: 'Never mind.' }),
    async plays(meh) {
      const over = meh.ends();
      const asks = meh.says('mcpServer/elicitation/request');
      await meh.send('h-1', 'Ask me');
      const request = await asks;
      await meh.pause(100);
      meh.dismisses(request, { action: 'decline', content: null, _meta: null });
      await over;
    },
  },
  form_is_interrupted: {
    policy: 'on-request',
    servers: ['linear'],
    mind: inOrder({ uses: [['mcp__linear__asks', {}]] }),
    async plays(meh) {
      const over = meh.ends();
      const asks = meh.says('mcpServer/elicitation/request');
      await meh.send('h-1', 'Ask me');
      const request = await asks;
      await meh.pause(100);
      meh.interrupts_a_form(request);
      await meh.interrupt();
      await over;
    },
  },
  form_we_decline: {
    policy: 'on-request',
    servers: ['linear'],
    mind: inOrder({ uses: [['mcp__linear__opens_a_page', {}]] }, { says: 'Never mind.' }),
    async plays(meh) {
      const over = meh.ends();
      const asks = meh.says('mcpServer/elicitation/request');
      await meh.send('h-1', 'Sign in');
      meh.replies(await asks, { action: 'decline', content: null, _meta: null });
      await over;
    },
  },
  approvals: {
    policy: 'untrusted',
    folder: calc,
    mind: inOrder(
      { uses: [run('touch made.txt')] },
      { uses: [patch('*** Update File: calc.py', '@@', ' def add(a, b):', '-    return a - b', '+    return a + b')] },
      { says: 'Done.' },
    ),
    plays: one(),
  },
  steer: {
    mind: ({ all }) => (all.includes('And test it') ? { says: 'Tested too.' } : { uses: [run('sleep 1')] }),
    async plays(meh) {
      const over = meh.ends();
      const runs = meh.says('item/started', ({ item }) => item.type === 'commandExecution');
      await meh.send('h-1', 'Build it');
      await runs;
      await meh.steer('h-2', 'And test it');
      await over;
    },
  },
  steer_as_the_turn_ends: {
    mind: ({ all }) => (all.includes('And test it') ? { says: 'Tested too.' } : { says: ['Built', ' it', ' now', '.'], slowly: 150 }),
    async plays(meh) {
      const wrote = meh.says('item/agentMessage/delta', ({ delta }) => delta === '.');
      const over = meh.ends();
      await meh.send('h-1', 'Build it');
      await wrote;
      await meh.steer('h-2', 'And test it');
      await over;
      await meh.pause(700);
    },
  },
  steer_after_the_turn: {
    mind: inOrder({ says: 'Built.' }),
    async plays(meh) {
      await one()(meh);
      await meh.steer('h-2', 'And test it');
    },
  },
  interrupted: {
    mind: inOrder({ says: 'I build.', uses: [run('sleep 20', { yield_time_ms: 20000 })] }, { says: 'Again.' }),
    async plays(meh) {
      let over = meh.ends();
      const runs = meh.says('item/started', ({ item }) => item.type === 'commandExecution');
      await meh.send('h-1', 'Build it');
      await runs;
      await meh.pause(200);
      await meh.interrupt();
      await over;
      over = meh.ends();
      await meh.send('h-2', 'Again');
      await over;
    },
  },
  interrupted_while_it_writes: {
    mind: inOrder({ says: ['I ', 'write ', 'a lot ', 'of ', 'words.'], slowly: 300 }),
    async plays(meh) {
      const over = meh.ends();
      const wrote = meh.says('item/agentMessage/delta', ({ delta }) => delta.startsWith('write'));
      await meh.send('h-1', 'Write');
      await wrote;
      await meh.interrupt();
      await over;
    },
  },
  interrupted_with_a_steer_pending: {
    mind: ({ all }) => (all.includes('And test it') ? { says: 'Tested.' } : { uses: [run('sleep 20', { yield_time_ms: 20000 })] }),
    async plays(meh) {
      const over = meh.ends();
      const runs = meh.says('item/started', ({ item }) => item.type === 'commandExecution');
      await meh.send('h-1', 'Build it');
      await runs;
      await meh.steer('h-2', 'And test it');
      await meh.interrupt();
      await over;
      await meh.pause(1000);
    },
  },
  resumed: {
    mind: inOrder({ says: 'Built.' }, { says: 'Tested.' }),
    async plays(meh) {
      await one()(meh);
      await meh.closes();
      await meh.opens(meh.thread);
      const over = meh.ends();
      await meh.send('h-2', 'And test it');
      await over;
    },
  },
  crashed: {
    mind: ({ all }) => (all.includes('Go on') ? { says: 'Built.' } : { uses: [run('sleep 20', { yield_time_ms: 20000 })] }),
    async plays(meh) {
      const runs = meh.says('item/started', ({ item }) => item.type === 'commandExecution');
      await meh.send('h-1', 'Build it');
      await runs;
      await meh.steer('h-2', 'And test it');
      await meh.crashes();
      await meh.opens(meh.thread);
      const over = meh.ends();
      await meh.send('h-3', 'Go on');
      await over;
    },
  },
  compacted: {
    settings: ['model_auto_compact_token_limit=1000'],
    mind: ({ number }) => (number === 1 ? { says: 'Built.', usage: [2000, 100, 20] } : { says: 'Again.', usage: [300, 100, 20] }),
    async plays(meh) {
      for (const [handover, text] of [['h-1', 'Build it'], ['h-2', 'And test it']]) {
        const over = meh.ends();
        await meh.send(handover, text);
        await over;
      }
    },
  },
  close_to_a_limit: {
    mind: ({ number }) => ({ says: 'Fine.', headers: number === 1 ? limits(80, 20) : limits(80, 21) }),
    async plays(meh) {
      for (const [handover, text] of [['h-1', 'Build it'], ['h-2', 'And test it']]) {
        const over = meh.ends();
        await meh.send(handover, text);
        await over;
      }
    },
  },
  limited: {
    mind: () => ({ status: 429, headers: limits(100, 20), error: { type: 'usage_limit_reached', message: 'The usage limit has been reached', plan_type: 'plus', resets_at: at } }),
    plays: one(),
  },
  limited_without_a_time: {
    mind: () => ({ status: 429, error: { type: 'usage_limit_reached', message: 'The usage limit has been reached' } }),
    plays: one(),
  },
  too_many_requests: {
    mind: () => ({ status: 429, error: { type: 'rate_limit', message: 'Slow down' } }),
    plays: one(),
  },
  signed_out: {
    mind: () => ({ status: 401, error: { message: 'Incorrect API key provided' } }),
    plays: one(),
  },
  failed: {
    mind: () => ({ status: 400, error: { type: 'invalid_request_error', message: 'That model cannot do this' } }),
    plays: one(),
  },
  refused: {
    mind: () => ({ says: 'Hm.', fails: { code: 'cyber_policy', message: 'This was flagged' } }),
    plays: one(),
  },
  retried: {
    mind: ({ number }) => (number === 1 ? { says: ['Half'], breaks_off: true } : { says: 'Built.' }),
    plays: one(),
  },
  overloaded: {
    mind: ({ number }) => (number === 1 ? { says: ['Half'], fails: { code: 'server_is_overloaded', message: 'Overloaded' } } : { says: 'Built.' }),
    plays: one(),
  },
  rerouted: {
    model: 'gpt-6.3-astra',
    mind: () => ({ says: 'Built.', headers: { 'openai-model': 'gpt-6.3-luna' } }),
    plays: one(),
  },
};
