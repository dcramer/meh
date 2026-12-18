import { createInterface } from 'node:readline';

const said = { content: [{ type: 'text', text: `40% of calc.py, says ${process.pid}` }] };
const answers = {
  initialize: { protocolVersion: '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'covered', version: '1' } },
  'tools/list': { tools: [{ name: 'covered', description: 'How much of calc.py is tested', inputSchema: { type: 'object' } }] },
  'tools/call': said,
};

createInterface({ input: process.stdin }).on('line', (line) => {
  const { id, method } = JSON.parse(line);
  if (id === undefined) return;
  const answer = answers[method] ? { result: answers[method] } : { error: { code: -32601, message: `no ${method}` } };
  process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', id, ...answer })}\n`);
});
