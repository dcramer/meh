export const hosts = () => ['radius.pi.dev'];

const LIST = `
  claude-opus-5 | Claude Opus 5 | Anthropic | 5 | 25
  claude-opus-5-6 | Claude Opus 5.6 | Anthropic | 4 | 20
  gpt-6.2-sol | GPT 6.2 Sol | OpenAI | 2 | 10
  gpt-6.3-astra | GPT 6.3 Astra | OpenAI | 8 | 40
  glm-5.4 | GLM-5.4 | Z.ai | 1.4 | 4.4
  recursive/flint | (Free) Flint (trains on data) | Recursive | 0 | 0
`;

const models = LIST.trim().split('\n').map((line) => {
  const [id, name, lab, input, output] = line.split('|').map((part) => part.trim());
  return {
    id,
    name,
    lab,
    type: 'chat',
    enabled: true,
    reasoning: true,
    thinkingLevelMap: { off: null, minimal: null, max: 'max' },
    input: ['text', 'image'],
    contextWindow: 1_000_000,
    maxTokens: 128_000,
    cost: { input: Number(input), output: Number(output), cacheRead: 0, cacheWrite: 0 },
  };
});

const answer = (status, body) => ({ status, body });

export function answers({ pathname }, key = '') {
  const isKnown = key.startsWith('Bearer sk-');
  if (!isKnown) return answer(401, { ok: false, error: 'invalid_token' });
  if (pathname === '/v1/context') return answer(200, { ok: true, organization: { id: 'org_pretend', name: 'Pretend' } });
  if (pathname === '/v1/config') return answer(200, { baseUrl: 'https://radius.pi.dev/v1', models });
  return answer(404, { ok: false, error: 'not_found' });
}
