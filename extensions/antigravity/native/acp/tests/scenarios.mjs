import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const inOrder = (...all) => ({ number }, _, folder) => {
  const does = all[Math.min(number, all.length) - 1];
  return typeof does === 'function' ? does(folder) : does;
};
const run = (CommandLine, more = {}) => ['run_command', { CommandLine, toolSummary: 'Runs it', WaitMsBeforeAsync: 10_000, ...more }];
const calc = (folder) => writeFileSync(join(folder, 'calc.py'), 'def add(a, b):\n    return a - b\n\n\ndef sub(a, b):\n    return a + b\n');
const one = (text = 'Go') => (meh) => meh.send('h-1', text);
const refuses = (code, status, message) => () => ({ status: code, error: { code, status, message } });
const DONE = { says: 'Done.' };
const asks = (...questions) => ({ uses: [['ask_question', { questions }]] });
const PORT = { question: 'Which port?', options: ['7433', '8080'], is_multi_select: false };
const PARTS = { question: 'Which parts?', options: ['Web', 'Server'], is_multi_select: true };
const step = (title, status) => ({ title, status });
const slow = (many, more = {}) => ({ says: Array.from({ length: many }, (_, at) => `Line ${at}. `), slowly: 60, ...more });
const mcp = (ToolName, Arguments = {}) => ['call_mcp_tool', { ServerName: 'linear', ToolName, Arguments }];
const isHelper = ({ all }) => all.includes('Look around in the folder') && !all.includes('Begin it');

const helped = (...main) => (asked, heard) => {
  if (isHelper(asked)) return asked.all.includes('functionResponse') ? { says: 'Nothing here.' } : { uses: [run('ls')], usage: [50, 10, 3, 0] };
  const own = heard.filter((it) => it.all.includes('Begin it')).length;
  return main[Math.min(own, main.length) - 1];
};

export const SCENARIOS = {
  text_and_reasoning: {
    mind: inOrder(
      { thinks: ['**Reading the question**\n\nI should look ', 'at both sides first.'], says: ['Both ', 'are ', 'fine.'] },
      { says: 'And again.' },
    ),
    async plays(meh) {
      await meh.send('h-1', 'Which one?');
      await meh.send('h-2', 'And now?');
    },
  },
  commands: {
    folder: calc,
    mind: inOrder(
      { says: 'I look first.', uses: [run('cat calc.py')] },
      { uses: [run('echo hi && exit 3')] },
      { uses: [run('echo one'), run('echo two')] },
      DONE,
    ),
    plays: one(),
  },
  file_changes: {
    folder: calc,
    mind: inOrder(
      (at) => ({ uses: [['read_file', { Path: join(at, 'calc.py') }]] }),
      (at) => ({ uses: [['edit_file', { Path: join(at, 'calc.py'), Edits: [{ Target: 'return a - b', Replacement: 'return a + b' }, { Target: 'return a + b', Replacement: 'c = a - b\n    return c' }] }]] }),
      (at) => ({ uses: [['write_file', { Path: join(at, 'new.txt'), Content: 'one\ntwo\n' }]] }),
      (at) => ({ uses: [['edit_file', { Path: join(at, 'calc.py'), Target: 'nowhere', Replacement: 'x' }]] }),
      DONE,
    ),
    plays: one(),
  },
  plan: {
    mind: inOrder(
      { uses: [['update_steps', { steps: [step('Look', 'in_progress'), step('Fix', 'pending')] }]] },
      { uses: [['update_steps', { steps: [step('Look', 'done'), step('Fix', 'in_progress')] }]] },
      DONE,
    ),
    plays: one(),
  },
  mcp: {
    servers: ['linear'],
    mind: inOrder(
      { uses: [mcp('find', { query: 'login' })] },
      { uses: [mcp('table'), mcp('picture')] },
      { uses: [mcp('fails', { query: 'x' })] },
      DONE,
    ),
    plays: one(),
  },
  mcp_server_with_underscores: {
    servers: ['my__linear'],
    mind: inOrder({ uses: [['call_mcp_tool', { ServerName: 'my__linear', ToolName: 'find', Arguments: { query: 'login' } }]] }, DONE),
    plays: one(),
  },
  question: {
    mind: inOrder(asks(PORT), DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      const request = await meh.questions();
      await meh.pause(300);
      meh.answers('8080', request, { action: 'accept', content: { q1: '2' } });
      await over;
    },
  },
  question_in_two_parts: {
    mind: inOrder(asks(PORT, PARTS), DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      const request = await meh.questions();
      await meh.pause(300);
      meh.answers('Something else');
      await meh.pause(100);
      meh.answers('Web, Server', request, { action: 'accept', content: { q1_other: 'Something else', q2: ['1', '2'] } });
      await over;
    },
  },
  question_is_dismissed: {
    mind: inOrder(asks(PORT), DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      const request = await meh.questions();
      await meh.pause(300);
      meh.dismisses(request, { action: 'decline' });
      await over;
    },
  },
  question_is_interrupted: {
    mind: inOrder(asks(PORT), DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      const request = await meh.questions();
      await meh.pause(300);
      meh.interrupt();
      meh.replies(request, { action: 'cancel' });
      await over;
    },
  },
  steer_while_it_writes: {
    mind: inOrder(slow(20), { says: 'You said to test it.' }),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('agent_message_chunk');
      await meh.pause(300);
      await Promise.all([over, meh.steer('h-2', 'Please also test it')]);
    },
  },
  steer_while_a_command_runs: {
    mind: inOrder({ uses: [run('sleep 1; echo ran')] }, { says: 'Now I test it.', uses: [run('echo tested')] }, DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('tool_call');
      await meh.pause(300);
      await Promise.all([over, meh.steer('h-2', 'Please also test it')]);
    },
  },
  steer_before_a_command: {
    mind: inOrder({ says: ['I will ', 'run ', 'it. '], slowly: 250, uses: [run('sleep 0.5; echo ran')] }, { says: 'Now I test it.' }, DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('agent_message_chunk');
      await Promise.all([over, meh.steer('h-2', 'Please also test it')]);
    },
  },
  two_steers: {
    mind: inOrder({ uses: [run('sleep 1; echo ran')] }, { uses: [run('sleep 0.6; echo again')] }, { says: 'Both are in.' }, DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('tool_call');
      await meh.pause(200);
      const first = meh.steer('h-2', 'Please also test it');
      await meh.pause(200);
      await Promise.all([over, first, meh.steer('h-3', 'And then format it')]);
    },
  },
  steer_as_the_turn_ends: {
    mind: inOrder({ says: 'Almost there.' }, { says: 'One more thing, done.' }),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('agent_message_chunk');
      await Promise.all([over, meh.steer('h-2', 'Please also test it')]);
    },
  },
  interrupted_while_it_writes: {
    mind: inOrder(slow(60), DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('agent_message_chunk');
      await meh.pause(300);
      meh.interrupt();
      await over;
      await meh.send('h-2', 'Go on');
    },
  },
  interrupted_while_a_command_runs: {
    mind: inOrder({ uses: [run('sleep 20')] }, DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('tool_call');
      await meh.pause(300);
      meh.interrupt();
      await over;
    },
  },
  interrupted_with_a_steer_pending: {
    mind: inOrder({ uses: [run('sleep 5; echo ran')] }, { says: 'I read what you added.' }),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('tool_call');
      await meh.pause(300);
      const steered = meh.steer('h-2', 'Please also test it');
      await meh.pause(300);
      meh.interrupt();
      await Promise.all([over, steered]);
      await meh.pause(1500);
    },
  },
  resumed: {
    mind: inOrder({ says: 'First.' }, { says: 'Second.' }),
    async plays(meh) {
      await meh.send('h-1', 'Go');
      await meh.pause(300);
      await meh.closes();
      await meh.opens(meh.session);
      await meh.send('h-2', 'Go on');
    },
  },
  crashed: {
    mind: inOrder(slow(60)),
    async plays(meh) {
      void meh.send('h-1', 'Go');
      await meh.says('agent_message_chunk');
      await meh.pause(300);
      await meh.crashes();
    },
  },
  crashed_with_a_steer_pending: {
    mind: inOrder({ uses: [run('sleep 5')] }),
    async plays(meh) {
      void meh.send('h-1', 'Go');
      await meh.says('tool_call');
      await meh.pause(200);
      void meh.steer('h-2', 'Please also test it');
      await meh.pause(300);
      await meh.crashes();
    },
  },
  background_command: {
    mind: inOrder({ uses: [run('sleep 1.5; echo built', { WaitMsBeforeAsync: 500 })] }, { says: 'It runs.' }, { says: 'It is built.' }),
    async plays(meh) {
      await meh.send('h-1', 'Go');
      await meh.pause(4500);
    },
  },
  timer: {
    mind: inOrder({ uses: [['schedule', { DurationSeconds: 2, Prompt: 'Look again' }]] }, { says: 'I wait.' }, { uses: [run('echo looked')] }, { says: 'I looked again.' }),
    async plays(meh) {
      await meh.send('h-1', 'Go');
      await meh.pause(6000);
    },
  },
  timer_is_steered: {
    mind: inOrder({ uses: [['schedule', { DurationSeconds: 1, Prompt: 'Look again' }]] }, { says: 'I wait.' }, { uses: [run('sleep 1.5; echo looked')] }, { says: 'I read what you added.' }),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('tool_call', (update) => update.name === 'run_command');
      await meh.pause(300);
      await Promise.all([over, meh.steer('h-2', 'Please also test it')]);
    },
  },
  timer_is_interrupted: {
    mind: inOrder({ uses: [['schedule', { DurationSeconds: 1, Prompt: 'Look again' }]] }, { says: 'I wait.' }, { uses: [run('sleep 8')] }, DONE),
    async plays(meh) {
      const over = meh.send('h-1', 'Go');
      await meh.says('tool_call', (update) => update.name === 'run_command');
      await meh.pause(300);
      meh.interrupt();
      await over;
    },
  },
  daemon_ends_after_the_turn: {
    mind: inOrder({ uses: [run('sleep 2; echo stopped', { IsDaemon: true, WaitMsBeforeAsync: 500 })] }, { says: 'It is up.' }, { uses: [run('echo looked')] }, { says: 'It went down.' }),
    async plays(meh) {
      await meh.send('h-1', 'Go');
      await meh.pause(6000);
    },
  },
  cron_starts_a_turn: {
    mind: inOrder({ uses: [['schedule', { CronExpression: '* * * * *', IsDaemon: true, ExactTiming: true, MaxIterations: 1, Prompt: 'Look again' }]] }, { says: 'It is set.' }, { uses: [run('sleep 1; echo looked')] }, { says: 'I looked again.' }),
    async plays(meh) {
      await meh.send('h-1', 'Go');
      await meh.says('tool_call', (update) => update.name === 'run_command');
      await meh.pause(5000);
    },
  },
  helper: {
    mind: helped({ uses: [['invoke_subagent', { TypeName: 'research', Role: 'Looks around', Prompt: 'Look around in the folder' }]] }, { says: 'I wait for it.' }, { says: 'It is done.' }),
    async plays(meh) {
      await meh.send('h-1', 'Begin it');
      await meh.pause(3000);
    },
  },
  limited: {
    mind: refuses(429, 'RESOURCE_EXHAUSTED', 'Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 47h1m5s.'),
    plays: one(),
  },
  key_is_refused: { mind: refuses(401, 'UNAUTHENTICATED', 'API key not valid'), plays: one() },
  failed: { mind: refuses(400, 'INVALID_ARGUMENT', 'The model does not exist'), plays: one() },
  refused: { mind: inOrder({ finish: 'SAFETY' }), plays: one() },
  too_long: { mind: inOrder({ says: 'It goes on and', finish: 'MAX_TOKENS' }, DONE), plays: one() },
  signed_out: { key: null, opens: false, mind: inOrder(DONE), plays: (meh) => meh.opens() },
};
