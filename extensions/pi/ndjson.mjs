export const eachLine = (from, hear) => {
  let rest = '';
  from.setEncoding('utf8').on('data', (data) => {
    const lines = (rest + data).split('\n');
    rest = lines.pop();
    lines.filter(Boolean).forEach(hear);
  });
};

export const writeLine = (to, message) => to.write(`${JSON.stringify(message)}\n`);
