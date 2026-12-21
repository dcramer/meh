import { createServer } from 'node:net';

const connected = new Set();
const known = new Map();

createServer((socket) => {
  connected.add(socket);
  let waiting = Buffer.alloc(0);
  socket.setNoDelay(true);
  socket.on('data', (data) => {
    waiting = waiting.length ? Buffer.concat([waiting, data]) : data;
    while (waiting.length >= 4 && waiting.length >= 4 + waiting.readUInt32BE()) {
      const end = 4 + waiting.readUInt32BE();
      const frame = waiting.subarray(0, end);
      waiting = waiting.subarray(end);
      const [to, from] = [frame.toString('hex', 4, 10), frame.toString('hex', 10, 16)];
      known.set(from, socket);
      const owner = known.get(to);
      for (const other of owner ? [owner] : connected) if (other !== socket) other.write(frame);
    }
  });
  socket.on('error', () => {});
  socket.on('close', () => {
    connected.delete(socket);
    for (const [address, owner] of known) if (owner === socket) known.delete(address);
  });
}).listen(2300, '127.0.0.1');
