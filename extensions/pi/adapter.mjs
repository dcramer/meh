import { Refused, later } from './asked.mjs';
import { eachLine, writeLine } from './lines.mjs';
import { Probe } from './probe.mjs';
import { Session } from './session.mjs';

const NO_METHOD = -32601;
const INTERNAL = -32603;
const FOR = {
  session: { it: Session, answers: ['start', 'say', 'steer', 'give_back', 'stop', 'stop_task', 'answer'] },
  probe: { it: Probe, answers: ['open', 'models', 'skills', 'ask', 'what_it_heard', 'files'] },
};

const { it: It, answers } = FOR[process.env.MEH_FOR];
const tell = (message) => writeLine(process.stdout, { jsonrpc: '2.0', ...message });
const asked = new Map();
const ask = (method) => {
  const [id, answer] = [`a${asked.size}`, later()];
  asked.set(id, answer);
  tell({ id, method });
  return answer.promise;
};
const its = new It((method, params) => tell({ method, ...(params ? { params } : {}) }), ask);

const answer = async ({ id, method, params, result: said, error: refused }) => {
  if (!method) return refused ? asked.get(id)?.reject(new Error(refused.message)) : asked.get(id)?.resolve(said);
  const isAsked = id !== undefined;
  try {
    if (!answers.includes(method)) throw new Refused(NO_METHOD, `Pi's adapter has no ${method}`);
    const result = await its[method](params);
    if (isAsked) tell({ id, result: result ?? {} });
  } catch (error) {
    if (isAsked) tell({ id, error: { code: error instanceof Refused ? error.code : INTERNAL, message: error.message } });
  }
};

eachLine(process.stdin, (line) => answer(JSON.parse(line)));
process.stdin.on('end', () => its.close());
process.on('SIGTERM', () => its.close());
