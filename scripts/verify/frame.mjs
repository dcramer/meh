import { inflateSync } from 'node:zlib';
import { png } from '../look/png.mjs';

export class Frame {
  constructor(bytes, width, height, at, { isBackwards = false } = {}) {
    Object.assign(this, { bytes, width, height });
    this.colour = isBackwards ? (x, y) => bytes.readUIntLE(at(x, y), 3) : (x, y) => bytes.readUIntBE(at(x, y), 3);
  }

  static ppm(bytes) {
    const [header, width, height] = bytes.toString('latin1', 0, 40).match(/^P6\s+(\d+)\s+(\d+)\s+255\s/);
    return new Frame(bytes, Number(width), Number(height), (x, y) => header.length + (y * width + x) * 3);
  }

  static bmp(bytes) {
    const [start, width, tall, bits] = [bytes.readUInt32LE(10), bytes.readInt32LE(18), bytes.readInt32LE(22), bytes.readUInt16LE(28)];
    if (bits !== 32) throw new Error(`the picture has ${bits} bits for each dot, and this reads 32`);
    const height = Math.abs(tall);
    return new Frame(bytes, width, height, (x, y) => start + ((tall > 0 ? height - 1 - y : y) * width + x) * 4, { isBackwards: true });
  }

  static png(bytes) {
    const [width, height] = [bytes.readUInt32BE(16), bytes.readUInt32BE(20)];
    const row = width * 3 + 1;
    const rows = inflateSync(bytes.subarray(41, 41 + bytes.readUInt32BE(33)));
    if (rows.length !== row * height) throw new Error("this only reads the pictures that it wrote");
    return new Frame(rows, width, height, (x, y) => y * row + 1 + x * 3);
  }

  is(other, place) {
    if (!place) return this.bytes.equals(other.bytes);
    const [left, top, width, height] = this.within(place);
    for (let y = top; y < top + height; y += 1) {
      for (let x = left; x < left + width; x += 1) if (this.colour(x, y) !== other.colour(x, y)) return false;
    }
    return true;
  }

  within([left, top, width, height]) {
    const [x, y] = [Math.max(left, 0), Math.max(top, 0)];
    return [x, y, Math.max(Math.min(left + width, this.width) - x, 0), Math.max(Math.min(top + height, this.height) - y, 0)];
  }

  colours(place) {
    const found = new Set();
    const [left, top, width, height] = this.within(place);
    for (let y = top; y < top + height; y += 1) {
      for (let x = left; x < left + width; x += 1) found.add(this.colour(x, y));
    }
    return found;
  }

  png() {
    const row = this.width * 3 + 1;
    const rows = Buffer.alloc(row * this.height);
    for (let y = 0; y < this.height; y += 1) {
      for (let x = 0; x < this.width; x += 1) rows.writeUIntBE(this.colour(x, y), y * row + 1 + x * 3, 3);
    }
    return png(this.width, this.height, rows);
  }
}
