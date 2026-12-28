import { StringDecoder } from 'node:string_decoder';

export const eachLine = (from, hear) => {
  const decoder = new StringDecoder('utf8');
  let rest = '';
  from.on('data', (data) => {
    const lines = (rest + decoder.write(data)).split('\n');
    rest = lines.pop();
    lines.filter(Boolean).forEach(hear);
  });
};

export const writeLine = (to, message) => to.write(`${JSON.stringify(message)}\n`);
