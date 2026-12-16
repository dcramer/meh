import { createInterface } from 'node:readline';

const tool = (name, description, ...fields) => ({
  name,
  description,
  inputSchema: {
    type: 'object',
    properties: Object.fromEntries(fields.map((field) => [field, { type: 'string' }])),
    required: fields,
  },
});
const tools = [
  tool('find_tickets', 'Find tickets by what they say, newest first.', 'text'),
  tool('make_ticket', 'Make a ticket, and give back its number.', 'title', 'body'),
  tool('close_ticket', 'Close a ticket, and say why.', 'number', 'reason'),
];

const answers = {
  initialize: ({ protocolVersion }) => ({
    protocolVersion,
    capabilities: { tools: {} },
    serverInfo: { name: 'tickets', version: '1.0.0' },
  }),
  'tools/list': () => ({ tools }),
  'tools/call': ({ name }) => ({ content: [{ type: 'text', text: `${name} worked, for pretend.` }] }),
};

if (process.argv.includes('--broken')) {
  console.error('tickets has no database');
  process.exit(1);
}

createInterface({ input: process.stdin }).on('line', (line) => {
  const { id, method, params } = JSON.parse(line);
  if (id === undefined) return;
  const result = answers[method]?.(params ?? {}) ?? {};
  console.log(JSON.stringify({ jsonrpc: '2.0', id, result }));
});
