import { readFileSync } from 'node:fs';
import { connect } from 'node:net';

const SECONDS_TO_GREET = 10;
const gives = (why) => {
  console.error(why);
  process.exit(1);
};
const asked = readFileSync(0);
const size = Buffer.alloc(4);
size.writeInt32LE(asked.length);
const said = [];
const socket = connect(Number(process.argv[2]), '127.0.0.1');
const silent = setTimeout(() => gives('nobody listens there yet'), SECONDS_TO_GREET * 1000);
socket.once('data', (greeting) => {
  clearTimeout(silent);
  said.push(greeting.subarray(1));
  socket.on('data', (data) => said.push(data));
  socket.write(Buffer.concat([size, asked]));
});
socket.on('error', (error) => gives(error.message));
socket.on('close', () => {
  const all = Buffer.concat(said);
  if (!all.length) gives('it hung up');
  process.stdout.write(all);
});
