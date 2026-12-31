import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const inOrder = (...all) => ({ number }) => all[Math.min(number, all.length) - 1];
const isHelper = ({ request }) => JSON.stringify(request.messages[0]).includes('Look around');
const calc = (folder) => writeFileSync(join(folder, 'calc.py'), 'def add(a, b):\n    return a - b\n');
const meh = (name) => ({ name, description: name, inputSchema: { type: 'object', properties: {} }, _meta: { 'anthropic/alwaysLoad': true } });
const PIXEL = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';

export const SCENARIOS = {
  text_and_thinking: {
    mind: inOrder(
      { thinks: ['**Reading the question**\n\n', 'I should look ', 'at both sides first.'], says: ['Both ', 'are ', 'fine.'] },
      { says: 'And again.' },
    ),
    async plays(meh) {
      let over = meh.ends();
      await meh.send('h-1', 'Which one?');
      await over;
      over = meh.ends();
      await meh.send('h-2', 'And now?');
      await over;
    },
  },
  tools: {
    folder(folder) {
      calc(folder);
      writeFileSync(join(folder, 'dot.png'), Buffer.from(PIXEL, 'base64'));
    },
    mind: ({ number, request }) => {
      const cwd = /working directory: (\S+)/i.exec(JSON.stringify(request))?.[1]?.replace(/\\n.*/, '') ?? '/';
      const at = (file) => join(cwd, file);
      return [
        { says: 'I look first.', uses: [['Read', { file_path: at('calc.py') }], ['Read', { file_path: at('dot.png') }]] },
        { uses: [['Edit', { file_path: at('calc.py'), old_string: 'a - b', new_string: 'a + b' }]] },
        { uses: [['Write', { file_path: at('new.txt'), content: 'one\ntwo\n' }]] },
        { uses: [['Bash', { command: 'echo hi && ls', description: 'List the files' }]] },
        { uses: [['Bash', { command: 'exit 3' }]] },
        { uses: [['Edit', { file_path: at('calc.py'), old_string: 'missing', new_string: 'x' }]] },
        { says: 'Done.' },
      ][Math.min(number, 7) - 1];
    },
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Fix it');
      await over;
    },
  },
  mcp: {
    tools: [meh('notify'), meh('skill_load')],
    servers: ['linear'],
    mind: inOrder(
      { uses: [['mcp__linear__find', { query: 'login' }]] },
      { uses: [['mcp__meh__notify', {}], ['mcp__meh__skill_load', { name: 'x' }]] },
      { says: 'Done.' },
    ),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Find it');
      await over;
    },
  },
  plan: {
    mind: inOrder(
      { uses: [['TaskCreate', { subject: 'Read it', description: 'Read all of it' }], ['TaskCreate', { subject: 'Fix it', description: 'Then fix' }]] },
      { uses: [['TaskUpdate', { taskId: '1', status: 'in_progress' }]] },
      { uses: [['TaskUpdate', { taskId: '1', status: 'completed' }]] },
      { says: 'Done.' },
    ),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Plan it');
      await over;
    },
  },
  subagent: {
    mind: (asked) => {
      if (isHelper(asked)) return asked.all.includes('tool_result') ? { says: 'Two files.' } : { uses: [['Bash', { command: 'ls', description: 'List' }]] };
      return asked.all.includes('Two files.') ? { says: 'It has two files.' } : { uses: [['Agent', { description: 'Look around', prompt: 'Look around here', subagent_type: 'general-purpose', model: 'haiku', run_in_background: false }]] };
    },
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Ask somebody');
      await over;
    },
  },
  subagent_in_background: {
    mind: (asked) => {
      if (isHelper(asked)) return asked.all.includes('tool_result') ? { says: 'Two files.' } : { uses: [['Bash', { command: 'sleep 2; ls', description: 'List' }]] };
      if (asked.last.includes('task-notification')) return { says: 'The helper is done.' };
      return asked.all.includes('tool_result') ? { says: 'It runs.' } : { uses: [['Agent', { description: 'Look around', prompt: 'Look around here', subagent_type: 'general-purpose', run_in_background: true }]] };
    },
    async plays(meh) {
      let over = meh.ends();
      await meh.send('h-1', 'Ask somebody');
      await over;
      over = meh.ends();
      await over;
    },
  },
  background_command: {
    mind: (asked) => {
      if (asked.last.includes('task-notification')) return { says: 'The tests passed.' };
      return asked.all.includes('tool_result') ? { says: 'They run.' } : { uses: [['Bash', { command: 'for i in 1 2 3 4 5; do echo line $i; sleep 1; done', description: 'Run the tests', run_in_background: true }]] };
    },
    async plays(meh) {
      let over = meh.ends();
      await meh.send('h-1', 'Run the tests');
      await over;
      over = meh.ends();
      await over;
    },
  },
  background_without_description: {
    mind: (asked) => (asked.all.includes('tool_result') ? { says: 'It runs.' } : { uses: [['Bash', { command: 'cd /tmp && sleep 30 > out.log 2>&1', run_in_background: true }]] }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Run it');
      const { params } = await meh.says('system', 'background_tasks_changed');
      await over;
      await meh.pause(500);
      const gone = meh.says('system', 'background_tasks_changed');
      await meh.ask('stop_task', { task: params.message.tasks[0].task_id });
      await gone;
      await meh.pause(1500);
    },
  },
  moved_to_background: {
    mind: (asked) => {
      if (asked.last.includes('task-notification')) return { says: 'It ended.' };
      return asked.all.includes('tool_result') ? { says: 'It goes on behind.' } : { uses: [['Bash', { command: 'sleep 7; echo done', description: 'Wait' }]] };
    },
    async plays(meh) {
      let over = meh.ends();
      const can_move = meh.says('system', 'task_started');
      await meh.send('h-1', 'Wait for it');
      await can_move;
      await meh.ask('move_to_background');
      await over;
      over = meh.ends();
      await over;
    },
  },
  steer: {
    mind: (asked) => (asked.all.includes('tool_result') ? { says: 'And tested.' } : { uses: [['Bash', { command: 'sleep 1' }]] }),
    async plays(meh) {
      const over = meh.ends();
      const runs = meh.uses('Bash');
      await meh.send('h-1', 'Build it');
      await runs;
      await meh.steer('h-2', 'And test it');
      await over;
    },
  },
  steer_as_the_turn_ends: {
    mind: (asked) => ({ says: asked.last.includes('One more') ? 'That too.' : 'Done.' }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Build it');
      await over;
      const next = meh.ends();
      await meh.steer('h-2', 'One more');
      await next;
    },
  },
  given_back: {
    mind: (asked) => (asked.all.includes('tool_result') ? { says: 'Done.' } : { uses: [['Bash', { command: 'sleep 1' }]] }),
    async plays(meh) {
      const over = meh.ends();
      const runs = meh.uses('Bash');
      await meh.send('h-1', 'Build it');
      await runs;
      await meh.steer('h-2', 'And test it');
      await meh.ask('give_back', { handover: 'h-2' });
      await over;
      await meh.ask('give_back', { handover: 'h-1' });
    },
  },
  interrupted: {
    mind: (asked) => (asked.last.includes('Go on') ? { says: 'On it.' } : { says: 'I wait.', uses: [['Bash', { command: 'sleep 20' }]] }),
    async plays(meh) {
      let over = meh.ends();
      const runs = meh.uses('Bash');
      await meh.send('h-1', 'Wait');
      await runs;
      await meh.pause(500);
      await meh.ask('interrupt');
      await over;
      over = meh.ends();
      await meh.send('h-2', 'Go on');
      await over;
    },
  },
  interrupted_with_a_held_message: {
    mind: (asked) => (asked.last.includes('And test') ? { says: 'Tested.' } : { uses: [['Bash', { command: 'sleep 20' }]] }),
    async plays(meh) {
      const over = meh.ends();
      const runs = meh.uses('Bash');
      await meh.send('h-1', 'Wait');
      await runs;
      await meh.steer('h-2', 'And test it');
      await meh.pause(300);
      await meh.ask('interrupt');
      await over;
      await meh.pause(1500);
    },
  },
  interrupted_while_it_writes: {
    mind: (asked) => (asked.last.includes('Go on') ? { says: 'On it.' } : { says: ['One ', 'two ', 'three ', 'four ', 'five ', 'six ', 'seven '], slowly: 300 }),
    async plays(meh) {
      let over = meh.ends();
      const writes = meh.says('stream_event');
      await meh.send('h-1', 'Count');
      await writes;
      await meh.pause(900);
      await meh.ask('interrupt');
      await over;
      over = meh.ends();
      await meh.send('h-2', 'Go on');
      await over;
    },
  },
  resumed: {
    mind: ({ number }) => ({ says: number === 1 ? 'First.' : 'Second.' }),
    async plays(meh) {
      let over = meh.ends();
      await meh.send('aaaaaaaa-1111-4111-8111-111111111111', 'One');
      await over;
      await meh.ask('stop');
      const resume = '11111111-2222-4333-8444-555555555555';
      await meh.ask('what_it_heard', { session: resume, config_dir: join(meh.home, 'account'), handovers: ['aaaaaaaa-1111-4111-8111-111111111111', 'bbbbbbbb-1111-4111-8111-111111111111'], last_known: null });
      await meh.start({ resume });
      over = meh.ends();
      await meh.send('cccccccc-1111-4111-8111-111111111111', 'Two');
      await over;
    },
  },
  wake_ups: {
    mind: (asked) => (asked.all.includes('tool_result') ? { says: 'Planned.' } : { uses: [
      ['CronCreate', { cron: '0 9 * * *', prompt: 'Look at the build', recurring: true }],
      ['CronCreate', { cron: '30 14 27 2 *', prompt: 'Wish them well', recurring: false }],
    ] }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Remind me');
      await over;
    },
  },
  compacted: {
    mind: (asked) => ({ says: asked.last.includes('summary') ? '<summary>They said hello.</summary>' : 'Hello.' }),
    async plays(meh) {
      let over = meh.ends();
      await meh.send('h-1', 'Hello');
      await over;
      over = meh.ends();
      await meh.send('h-2', '/compact');
      await over;
      over = meh.ends();
      await meh.send('h-3', 'Still there?');
      await over;
    },
  },
  cleared: {
    mind: () => ({ says: 'Hello.' }),
    async plays(meh) {
      for (const [handover, words] of [['h-1', 'Hello'], ['h-2', '/clear'], ['h-3', 'Hello again']]) {
        const over = meh.ends();
        await meh.send(handover, words);
        await over;
      }
    },
  },
  retried: {
    mind: ({ number }) => (number === 1 ? { status: 529, kind: 'overloaded_error', message: 'Overloaded' } : number === 2 ? { status: 500, kind: 'api_error', message: 'Oops' } : { says: 'There.' }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Hello');
      await over;
    },
  },
  failed: {
    mind: () => ({ status: 400, kind: 'invalid_request_error', message: 'That is too much' }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Hello');
      await over;
    },
  },
  signed_out: {
    env: { CLAUDE_CODE_MAX_RETRIES: '1' },
    mind: () => ({ status: 401, kind: 'authentication_error', message: 'invalid x-api-key' }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Hello');
      await over;
    },
  },
  refused: {
    mind: () => ({ says: 'I can’t', stop: 'refusal', category: 'cyber' }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Hello');
      await over;
    },
  },
  limited: {
    signs_in_with: 'CLAUDE_CODE_OAUTH_TOKEN',
    mind: () => ({
      status: 429, kind: 'rate_limit_error', message: 'You have hit your limit',
      headers: {
        'anthropic-ratelimit-unified-status': 'rejected', 'anthropic-ratelimit-unified-representative-claim': 'five_hour', 'anthropic-ratelimit-unified-reset': '1899999999',
        'anthropic-ratelimit-unified-5h-utilization': '1', 'anthropic-ratelimit-unified-5h-reset': '1899999999', 'anthropic-ratelimit-unified-7d-utilization': '0.4', 'anthropic-ratelimit-unified-7d-reset': '1899999999', 'x-should-retry': 'false',
      },
    }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Hello');
      await over;
    },
  },
  close_to_a_limit: {
    signs_in_with: 'CLAUDE_CODE_OAUTH_TOKEN',
    mind: () => ({
      says: 'Hello.',
      headers: {
        'anthropic-ratelimit-unified-status': 'allowed_warning', 'anthropic-ratelimit-unified-representative-claim': 'seven_day', 'anthropic-ratelimit-unified-reset': '1899999999',
        'anthropic-ratelimit-unified-5h-utilization': '0.2', 'anthropic-ratelimit-unified-5h-reset': '1899999999', 'anthropic-ratelimit-unified-7d-utilization': '0.9', 'anthropic-ratelimit-unified-7d-reset': '1899999999', 'anthropic-ratelimit-unified-7d-surpassed-threshold': '0.75',
      },
    }),
    async plays(meh) {
      const over = meh.ends();
      await meh.send('h-1', 'Hello');
      await over;
    },
  },
  workflow: {
    mind: (asked) => {
      if (asked.request.messages[0] && JSON.stringify(asked.request.messages).includes('Count to')) return { says: 'Counted.' };
      if (asked.last.includes('task-notification')) return { says: 'All counted.' };
      if (asked.all.includes('tool_result')) return { says: 'It runs.' };
      const script = "export const meta = { name: 'count', description: 'Counts', phases: [{ title: 'Count' }, { title: 'Check' }] };\nphase('Count');\nawait parallel([() => agent('Count to one', { label: 'count:one' }), () => agent('Count to two', { label: 'count:two' })]);\nphase('Check');\nawait agent('Count to three', { label: 'check:all' });\nreturn 'ok';";
      return { uses: [['Workflow', { script }]] };
    },
    async plays(meh) {
      let over = meh.ends();
      await meh.send('h-1', 'ultracode: use a workflow to count');
      await over;
      over = meh.ends();
      await over;
    },
  },
  crashed: {
    mind: () => ({ uses: [['Bash', { command: 'sleep 20' }]] }),
    async plays(meh) {
      const { execFileSync } = await import('node:child_process');
      const runs = meh.uses('Bash');
      await meh.send('h-1', 'Wait');
      await runs;
      const closed = meh.until(({ method }) => method === 'closed');
      const claude = execFileSync('pgrep', ['-P', meh.sidecar.pid], { encoding: 'utf8' }).trim().split('\n');
      for (const pid of claude) process.kill(Number(pid), 'SIGKILL');
      await closed;
    },
  },
};
