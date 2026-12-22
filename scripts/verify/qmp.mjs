import { connect } from 'node:net';

const SECONDS_TO_ANSWER = 30;
const gives = (why) => {
  console.error(why);
  process.exit(1);
};
const [path, asked] = process.argv.slice(2);
const socket = connect(path);
const commands = JSON.parse(asked);
let text = '';
setTimeout(() => gives("the VM didn't answer"), SECONDS_TO_ANSWER * 1000);
socket.on('error', (error) => gives(error.message));
socket.on('close', () => gives('the VM hung up'));
socket.on('data', (data) => {
  text += data;
  const lines = text.split('\n');
  text = lines.pop();
  for (const line of lines) {
    const said = JSON.parse(line);
    if (said.error) gives(said.error.desc);
    if (said.QMP) socket.write('{"execute":"qmp_capabilities"}\n');
    if ('return' in said) {
      const next = commands.shift();
      if (!next) process.exit(0);
      socket.write(JSON.stringify(next) + '\n');
    }
  }
});
