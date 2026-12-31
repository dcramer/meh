import { createInterface } from 'node:readline';
const say = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
const tool = { name: 'find', description: 'Finds an issue', inputSchema: { type: 'object', properties: { query: { type: 'string' } } }, _meta: { 'anthropic/alwaysLoad': true } };
createInterface({ input: process.stdin }).on('line', (line) => {
  const { id, method, params } = JSON.parse(line);
  if (id === undefined) return;
  if (method === 'initialize') say({ id, result: { protocolVersion: params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: 'linear', version: '1' } } });
  else if (method === 'tools/list') say({ id, result: { tools: [tool] } });
  else if (method === 'tools/call') say({ id, result: { content: [{ type: 'text', text: 'One issue' }] } });
  else say({ id, error: { code: -32601, message: 'no' } });
});
