const DAY = 86_400_000;
const GOES_BACK = 90;
const KEPT_WHOLE = 30;
const ME = '1';
const COLLEAGUE = '2';

const BUILT_IN = { 'span.duration': 'number', 'gen_ai.usage.input_tokens': 'number', 'gen_ai.usage.output_tokens': 'number' };
const MOST_FIELDS = 20;
const MOST_GROUPS = 10;
const MOST_ROWS = 100;

class Refuses extends Error {}

const refuse = (why) => {
  throw new Refuses(why);
};

function attribute(name) {
  const [, tag, kind] = name.match(/^tags\[([^,\]]+),(number|string)\]$/) ?? [];
  if (tag) return { name: tag, kind };
  if (!/^[\w.]+$/.test(name)) refuse(`${name} isn't an attribute`);
  return { name, kind: BUILT_IN[name] ?? 'string' };
}

const read = ({ name, kind }) => (span) => (typeof span[name] === kind ? span[name] : undefined);

function lexed(query) {
  const words = [];
  const each = /\s*(?:(\(|\)|OR(?=\s))|(!?)has:((?:tags\[[^\]]+\]|[\w.])+)|(!?)((?:tags\[[^\]]+\]|[\w.])+):(\[[^\]]*\]|"(?:\\.|[^"\\])*"|[^\s()]+))/y;
  while (query.slice(each.lastIndex).trim()) {
    const from = each.lastIndex;
    const found = each.exec(query) ?? refuse(`Invalid query near ${query.slice(from)}`);
    const [, mark, hasnt, had, isnt, key, value] = found;
    if (mark) words.push(mark);
    else if (had) words.push({ is: (one) => one !== undefined, of: attribute(had), not: hasnt });
    else words.push({ is: matches(value), of: attribute(key), not: isnt });
  }
  return words;
}

const bare = (value) => value.replace(/^"([\s\S]*)"$/, '$1').replace(/\\(.)/g, '$1');

function matches(value) {
  const all = value.startsWith('[') ? value.slice(1, -1).split(',').map((one) => bare(one.trim())) : [bare(value)];
  return (one) => one !== undefined && all.includes(String(one));
}

function filter(query) {
  const words = lexed(query);
  const some = () => {
    const parts = [every()];
    while (words[0] === 'OR') {
      words.shift();
      parts.push(every());
    }
    return (span) => parts.some((part) => part(span));
  };
  const every = () => {
    const parts = [];
    while (words.length && words[0] !== ')' && words[0] !== 'OR') {
      const word = words.shift();
      if (word === '(') {
        parts.push(some());
        if (words.shift() !== ')') refuse('Invalid query: a parenthesis is open');
      } else {
        const value = read(word.of);
        parts.push((span) => Boolean(word.not) !== word.is(value(span)));
      }
    }
    return (span) => parts.every((part) => part(span));
  };
  const all = some();
  return words.length ? refuse('Invalid query: a parenthesis too many') : all;
}

const sum = (all) => all.reduce((one, other) => one + other, 0);

const middle = (all) => {
  const sorted = [...all].sort((a, b) => a - b);
  return sorted[Math.floor((sorted.length - 1) / 2)];
};

function measured(field) {
  if (field === 'count()') return (spans) => spans.length;
  const [, how, what] = field.match(/^(p50|sum|count_unique)\((.+)\)$/) ?? refuse(`${field} isn't a function`);
  const its = attribute(what);
  if (how !== 'count_unique' && its.kind !== 'number') refuse(`${what} is invalid for parameter 1 in ${how}. It's a string type field`);
  const values = (spans) => spans.map(read(its)).filter((value) => value !== undefined);
  const does = { p50: middle, sum, count_unique: (all) => new Set(all).size }[how];
  return (spans) => (values(spans).length ? does(values(spans)) : how === 'p50' ? null : 0);
}

const isAFunction = (field) => field.endsWith(')');

function grouped(spans, names) {
  const reads = names.map((name) => read(attribute(name)));
  const groups = new Map();
  for (const span of spans) {
    const of = reads.map((its) => its(span) ?? null);
    const key = JSON.stringify(of);
    if (!groups.has(key)) groups.set(key, { of, spans: [] });
    groups.get(key).spans.push(span);
  }
  return [...groups.values()];
}

function sorted(groups, sort, names) {
  const [, down, by] = sort.match(/^(-?)(.+)$/);
  const at = names.indexOf(by);
  const value = at < 0 ? measured(by) : undefined;
  const ranked = groups.map((group) => [value ? value(group.spans) : group.of[at], group]);
  return ranked.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0) * (down ? -1 : 1)).map(([, group]) => group);
}

function rows(spans, params) {
  const fields = params.getAll('field');
  const [per, sort] = [Number(params.get('per_page') ?? 50), params.get('sort')];
  if (!fields.length || fields.length > MOST_FIELDS) refuse('A table has 1 to 20 fields');
  if (!(per > 0 && per <= MOST_ROWS)) refuse('Invalid per_page value. Must be between 1 and 100.');
  if (sort && !fields.includes(sort.replace(/^-/, ''))) refuse('orderby must also be in the selected columns or groupby');
  const names = fields.filter((field) => !isAFunction(field));
  const groups = grouped(spans, names);
  if (!names.length && !groups.length) groups.push({ of: [], spans: [] });
  const data = (sort ? sorted(groups, sort, names) : groups).slice(0, per).map(({ of, spans }) => Object.fromEntries(fields.map((field) => [field, isAFunction(field) ? measured(field)(spans) : of[names.indexOf(field)]])));
  return { data, meta: { fields: Object.fromEntries(fields.map((field) => [field, isAFunction(field) ? 'number' : 'string'])), dataset: 'spans', dataScanned: 'full' } };
}

function lines(spans, params, from, to, dataScanned) {
  const [axes, names, sort, top] = [params.getAll('yAxis'), params.getAll('groupBy'), params.get('sort'), Number(params.get('topEvents'))];
  if (params.get('interval') !== '1d') refuse('This only knows days');
  if (!names.length || !sort || !(top > 0 && top <= MOST_GROUPS)) refuse('topEvents needs groupBy, sort, and 1 to 10 of them');
  const days = [];
  for (let day = Math.floor(from / DAY) * DAY; day < to; day += DAY) days.push(day);
  const most = sorted(grouped(spans, names), sort, names).slice(0, top);
  const timeSeries = most.flatMap(({ of, spans }, order) => {
    const byDay = Map.groupBy(spans, (span) => Math.floor(span.at / DAY) * DAY);
    return axes.map((yAxis) => ({
      yAxis,
      groupBy: names.map((key, at) => ({ key, value: of[at] })),
      meta: { valueType: yAxis.includes('duration') ? 'duration' : 'number', valueUnit: yAxis.includes('duration') ? 'millisecond' : null, interval: DAY, isOther: false, order, dataScanned },
      values: days.map((timestamp) => {
        const its = byDay.get(timestamp) ?? [];
        return { timestamp, value: measured(yAxis)(its) ?? 0, incomplete: timestamp + DAY > Date.now(), sampleCount: its.length, sampleRate: its.length ? 1 : null, confidence: its.length ? 'high' : null };
      }),
    }));
  });
  return { timeSeries, meta: { dataset: 'spans', start: from, end: to } };
}

function randomly(seed) {
  let at = seed;
  return () => (at = (at * 48_271) % 2_147_483_647) / 2_147_483_647;
}

const THREADS = ['Round the total to cents', 'Speed up the search', 'Fix the flaky login test', 'Move the emails to a queue', 'Read prices from the warehouse', 'Clean up the build', 'Explain why the cart is empty', 'Draw the new landing page', 'Update the packages', 'Say why a payment failed'];
const sent = [];
const threadId = (at) => sent[at] ?? `01b2c3d4-0000-7000-8000-${String(at).padStart(12, '0')}`;

const MODELS = [
  { model: 'claude-opus-5-5', effort: 'high', turns: 14, takes: (ago) => (ago > 12 ? 3700 : 5200), starts: () => 1.3, cost: 0.4 },
  { model: 'gpt-6.3-astra', effort: 'medium', turns: 7, takes: () => 6800, starts: () => 1.9 },
  { model: 'claude-haiku-5-5', turns: 4, takes: () => 1900, starts: () => 0.6, cost: 0.02 },
];

const COMMANDS = [
  { command: 'cargo clippy', project: 'calc', takes: (ago) => (ago > 9 ? 62_000 : 108_000) },
  { command: 'cargo test', project: 'calc', takes: () => 95_000, fails: 0.12, stops: (ago) => (ago > 9 ? 0 : 0.5) },
  { command: 'npm test', project: 'website', takes: () => 21_000, fails: (ago) => (ago > 8 ? 0.08 : 0.55) },
  { command: 'git status', project: 'calc', takes: () => 40 },
];

const FILES = [
  { tool: 'Read', takes: 90, times: 6 },
  { tool: 'Edit', takes: 160, times: 3 },
  { tool: 'Grep', takes: 700, times: 3 },
  { tool: 'WebFetch', takes: 4200, times: 0.4 },
  { tool: 'mcp__linear__get_issue', takes: 900, times: 0.5 },
];

const isNth = (ago, turn, every) => (ago * 31 + turn * 17) % every === 0;
const BLOCKS = {
  'claude-opus-5-5': (ago, turn) => isNth(ago, turn, 41) && { category: 'cyber', outcome: 'switched', went_on_with: 'claude-haiku-5-5' },
  'gpt-6.3-astra': (ago, turn) => isNth(ago, turn, 37) && { category: 'cyber', outcome: 'stopped' },
  'claude-haiku-5-5': (ago, turn) => isNth(ago, turn, 29) && { category: 'bio', outcome: 'went_on' },
};
const blockedOn = (model, ago, turn) => Object.fromEntries(Object.entries({ ...BLOCKS[model]?.(ago, turn), model }).map(([key, value]) => [`meh.blocked.${key}`, value]));

const steady = (all) => all.map((it) => Object.fromEntries(Object.entries(it).map(([key, value]) => [key, typeof value === 'function' ? () => value(GOES_BACK) : value])));
const now = (value, ago) => (typeof value === 'function' ? value(ago) : (value ?? 0));

function history({ days = GOES_BACK, isSteady = false, user = ME, models = MODELS, commands = COMMANDS }) {
  const random = randomly(20_261 + Number(user));
  const about = (value) => value * Math.exp(0.5 * (random() + random() + random() - 1.5));
  const all = [];
  const today = Math.floor(Date.now() / DAY) * DAY;
  const [its, runs] = isSteady ? [steady(models), steady(commands)] : [models, commands];
  for (let ago = days; ago >= 0; ago -= 1) {
    const isBusy = ago % 7 < 5 || ago < 14 ? 1 : 0.7;
    const kept = ago > KEPT_WHOLE ? 0.2 : 1;
    const span = (more) => ({ at: Math.min(today - ago * DAY + random() * DAY, Date.now() - 1), 'user.id': user, ...more });
    let turn = 0;
    for (const { model, effort, turns, takes, starts, cost } of its) {
      for (let at = 0; at < turns * isBusy * kept; at += 1) {
        turn += 1;
        const thread = Math.floor(random() * THREADS.length);
        const shared = { trace: `${user}-${ago}-${turn}`, 'gen_ai.conversation.id': threadId(thread), 'meh.project': thread % 3 ? 'calc' : 'website', 'gen_ai.agent.name': model.startsWith('gpt') ? 'codex' : 'claude' };
        const chat = { ...shared, 'gen_ai.operation.name': 'chat', 'gen_ai.response.model': model, 'gen_ai.request.model': model, 'gen_ai.request.reasoning.level': effort };
        const paid = cost && about(cost);
        const blocked = blockedOn(model, ago, turn);
        all.push(span({ ...shared, ...(blocked['meh.blocked.outcome'] && blocked), 'gen_ai.operation.name': 'invoke_agent', 'meh.thread.title': THREADS[thread], 'meh.cost_usd': paid, 'span.duration': about(300_000) }));
        all.push(span({ ...chat, 'meh.usage.of': 'rest', 'meh.cost_usd': paid, 'span.duration': about(300_000) }));
        for (let response = 0; response < 5; response += 1) {
          all.push(span({ ...chat, 'meh.usage.of': 'response', 'meh.cost_usd': cost && 0, 'span.duration': about(now(takes, ago)), 'gen_ai.response.time_to_first_chunk': about(now(starts, ago)), 'gen_ai.usage.input_tokens': about(42_000), 'gen_ai.usage.output_tokens': about(480) }));
        }
        const tool = { ...shared, 'gen_ai.operation.name': 'execute_tool' };
        for (const { tool: name, takes, times } of FILES) for (let use = random(); use < times; use += 1) all.push(span({ ...tool, 'gen_ai.tool.name': name, 'span.duration': about(takes) }));
        for (const { command, project, takes, fails, stops } of runs) {
          const how = random();
          const error = how < now(fails, ago) ? 'tool_failed' : how > 1 - now(stops, ago) ? 'interrupted' : undefined;
          const lasts = about(now(takes, ago)) * (error === 'interrupted' ? 0.1 : 1);
          all.push(span({ ...tool, 'meh.project': project, 'gen_ai.tool.name': 'Bash', 'meh.command': command, 'meh.commands': command, 'meh.commands.count': 1, 'error.type': error, 'span.duration': lasts }));
        }
        all.push(span({ ...tool, 'gen_ai.tool.name': 'Bash', 'meh.command': 'cargo fmt', 'meh.commands': 'cargo fmt,cargo test', 'meh.commands.count': 2, 'span.duration': about(90_000 + (GOES_BACK - ago) * 1000) }));
      }
    }
  }
  return all;
}

const colleague = () => history({ user: COLLEAGUE, days: KEPT_WHOLE, models: [{ model: 'somebody-elses', effort: 'high', turns: 40, takes: (ago) => (ago > 9 ? 1000 : 90_000), starts: () => 1, cost: 9 }] });

const aTest = () => ['invoke_agent', 'chat'].map((operation) => ({ at: Date.now() - DAY / 2, trace: 'a-test', 'user.id': ME, 'gen_ai.operation.name': operation, 'gen_ai.request.model': 'test', 'gen_ai.agent.name': 'meh', 'span.duration': 1000 }));

const STARTS_LATER = MODELS.map((its) => (its.model === 'claude-haiku-5-5' ? { ...its, turns: 6, starts: (ago) => (ago > 8 ? 0.6 : 1.4) } : its));

const HISTORIES = {
  'landing-page': () => [...aTest(), ...colleague()],
  emails: () => history({ days: 3 }),
  warehouse: () => history({ isSteady: true }),
  'ios-app': () => history({ days: KEPT_WHOLE - 2, models: STARTS_LATER }),
};
const FAILS = {
  gateway: { status: 429, body: { detail: 'You are attempting to use this endpoint too frequently. Limit is 30 requests in 1 seconds' } },
  payments: { status: 503, body: { detail: 'Service temporarily unavailable.' } },
};
const isPartly = (slug, query) => slug === 'search' && query.includes('gen_ai.operation.name:chat');

const known = new Map();

export function hears(bytes) {
  for (const [, id] of bytes.toString('latin1').matchAll(/gen_ai\.conversation\.id[^\w]{1,6}([0-9A-Z]{26})/g)) {
    if (sent.includes(id)) continue;
    sent.push(id);
    known.clear();
  }
}

const spansOf = (slug) => {
  if (!known.has(slug)) known.set(slug, (HISTORIES[slug] ?? (() => [...history({}), ...colleague()]))());
  return known.get(slug);
};

const TAKES = {
  events: ['dataset', 'project', 'query', 'start', 'end', 'field', 'sort', 'per_page'],
  'events-timeseries': ['dataset', 'project', 'query', 'start', 'end', 'yAxis', 'groupBy', 'topEvents', 'excludeOther', 'interval', 'sort'],
};

export function explores(what, { slug }, params) {
  if (FAILS[slug]) return FAILS[slug];
  try {
    const odd = [...params.keys()].find((name) => !TAKES[what].includes(name));
    if (odd) refuse(`This doesn't know ${odd}`);
    if (params.get('dataset') !== 'spans') refuse('This only knows spans');
    const [from, to] = ['start', 'end'].map((name) => Date.parse(`${params.get(name)}Z`));
    if (!(from < to)) refuse('start must be before end');
    const fits = filter(params.get('query') ?? '');
    const spans = spansOf(slug).filter((span) => span.at >= from && span.at < to && fits(span));
    const body = what === 'events' ? rows(spans, params) : lines(spans, params, from, to, isPartly(slug, params.get('query')) ? 'partial' : 'full');
    return { status: 200, body };
  } catch (error) {
    if (error instanceof Refuses) return { status: 400, body: { detail: error.message } };
    throw error;
  }
}
