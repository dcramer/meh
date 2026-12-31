import { createInterface } from 'node:readline';
const say = (message) => process.stdout.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`);
const PIXEL = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';
const takes = { type: 'object', properties: { query: { type: 'string' } } };
const field = (properties, required) => ({ type: 'object', properties, required });
const FORMS = {
  asks: { message: 'Where should it go?', requestedSchema: field({
    place: { type: 'string', title: 'Place', enum: ['staging', 'production'] },
    note: { type: 'string', title: 'Note' },
  }, ['place']) },
  asks_a_number: { message: 'How many?', requestedSchema: field({ count: { type: 'integer', title: 'Count', minimum: 1, maximum: 5 } }, ['count']) },
};
const RESULTS = {
  find: { content: [{ type: 'text', text: 'One issue' }] },
  table: { content: [{ type: 'text', text: '{"rows":2}' }], structuredContent: { rows: 2 } },
  picture: { content: [{ type: 'image', data: PIXEL, mimeType: 'image/png' }] },
  fails: { content: [{ type: 'text', text: 'No such issue' }], isError: true },
};
const names = [...Object.keys(RESULTS), ...Object.keys(FORMS), 'opens_a_page'];
const waits = new Map();
let asked = 0;
createInterface({ input: process.stdin }).on('line', (line) => {
  const { id, method, params, result } = JSON.parse(line);
  if (id === undefined) return;
  if (waits.has(id)) {
    say({ id: waits.get(id), result: { content: [{ type: 'text', text: JSON.stringify(result) }] } });
    waits.delete(id);
  } else if (method === 'initialize') say({ id, result: { protocolVersion: params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: 'linear', version: '1' } } });
  else if (method === 'tools/list') say({ id, result: { tools: names.map((name) => ({ name, description: name, inputSchema: takes, annotations: { readOnlyHint: true } })) } });
  else if (method === 'tools/call') {
    const { name } = params;
    if (RESULTS[name]) return say({ id, result: RESULTS[name] });
    const its = `asks-${++asked}`;
    waits.set(its, id);
    const page = { mode: 'url', message: 'Sign in first', url: 'https://example.com', elicitationId: its };
    say({ id: its, method: 'elicitation/create', params: FORMS[name] ?? page });
  } else say({ id, error: { code: -32601, message: 'no' } });
});
