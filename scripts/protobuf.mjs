export const decode = (from) => {
  const all = [];
  let at = 0;
  const number = () => {
    let value = 0;
    for (let by = 1; ; by *= 128) {
      const byte = from[at++];
      value += (byte & 127) * by;
      if (byte < 128) return value;
    }
  };
  while (at < from.length) {
    const key = number();
    const kind = key & 7;
    if (kind === 0) all.push([key >> 3, number()]);
    else if (kind === 1) all.push([key >> 3, from.readDoubleLE((at += 8) - 8)]);
    else if (kind === 5) all.push([key >> 3, from.readFloatLE((at += 4) - 4)]);
    else {
      const length = number();
      all.push([key >> 3, from.subarray(at, (at += length))]);
    }
  }
  return all;
};
export const fields = (from) => Object.fromEntries(decode(from));

export const varint = (value) => (value < 128 ? [value] : [(value & 127) | 128, ...varint(value >> 7)]);
export const bytes = (field, its) => Buffer.concat([Buffer.from([(field << 3) | 2, ...varint(its.length)]), its]);
