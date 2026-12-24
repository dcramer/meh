const varint = (value) => {
  const bytes = [];
  let rest = BigInt(value);
  for (; rest > 127n; rest >>= 7n) bytes.push(Number(rest & 127n) | 128);
  return Buffer.from([...bytes, Number(rest)]);
};
const bytes = (field, its) => Buffer.concat([varint((field << 3) | 2), varint(its.length), its]);
export const message = (field, ...parts) => bytes(field, Buffer.concat(parts));
export const text = (field, its) => bytes(field, Buffer.from(its));
export const whole = (field, its) => Buffer.concat([varint(field << 3), varint(its)]);
export const double = (field, its) => {
  const eight = Buffer.alloc(8);
  eight.writeDoubleLE(its);
  return Buffer.concat([varint((field << 3) | 1), eight]);
};

export const fieldsOf = (from) => {
  const all = {};
  let at = 0;
  const number = () => {
    let value = 0n;
    for (let shift = 0n; ; shift += 7n) {
      const byte = from[at++];
      value |= BigInt(byte & 127) << shift;
      if (byte < 128) return Number(value);
    }
  };
  while (at < from.length) {
    const key = number();
    const kind = key & 7;
    let value;
    if (kind === 0) value = number();
    else if (kind === 1) value = from.readDoubleLE((at += 8) - 8);
    else if (kind === 2) {
      const length = number();
      value = from.subarray(at, (at += length));
    } else if (kind === 5) value = from.readFloatLE((at += 4) - 4);
    else throw new Error("idb said something odd");
    all[key >> 3] = value;
  }
  return all;
};

const framed = (its) => {
  const head = Buffer.alloc(5);
  head.writeUInt32BE(its.length, 1);
  return Buffer.concat([head, its]);
};

export const asks = (link, method, hears = () => {}) => {
  const stream = link.request({
    ":method": "POST",
    ":path": `/idb.CompanionService/${method}`,
    "content-type": "application/grpc",
    te: "trailers",
  });
  let waiting = Buffer.alloc(0);
  let last = Buffer.alloc(0);
  let status;
  const reads = (headers) => {
    if (headers["grpc-status"] === undefined) return;
    status = { code: Number(headers["grpc-status"]), why: decodeURIComponent(headers["grpc-message"] ?? "") };
  };
  stream.on("response", reads).on("trailers", reads);
  stream.on("data", (more) => {
    waiting = Buffer.concat([waiting, more]);
    while (waiting.length >= 5 && waiting.length >= 5 + waiting.readUInt32BE(1)) {
      const end = 5 + waiting.readUInt32BE(1);
      last = waiting.subarray(5, end);
      waiting = waiting.subarray(end);
      hears(last);
    }
  });
  const answer = new Promise((done, failed) => {
    stream.once("error", failed);
    stream.once("close", () => {
      if (status?.code === 0) done(last);
      else failed(Object.assign(new Error(status?.why || "idb stopped answering"), { code: status?.code }));
    });
  });
  answer.catch(() => {});
  return { answer, send: (its) => stream.write(framed(its)), end: () => stream.end(), stop: () => stream.close() };
};
