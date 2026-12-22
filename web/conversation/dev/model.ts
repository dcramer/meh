const FLOAT = 5126;
const SHORT = 5123;
const AROUND = 48;

const FOOT: [number, number][] = [[0, 0], [0.9, 0], [0.95, 0.12], [0.9, 0.28], [0.7, 0.36], [0.62, 0.5], [0.42, 0.75], [0.3, 1.15], [0.26, 1.5], [0.5, 1.56], [0.52, 1.64], [0.3, 1.72]];
const HEAD = Array.from({ length: 13 }, (_, i): [number, number] => {
  const turn = -0.95 + (i / 12) * (Math.PI / 2 + 0.95);
  return [0.46 * Math.cos(turn), 2.06 + 0.46 * Math.sin(turn)];
});
const PAWN = [...FOOT, ...HEAD];

const base64 = (bytes: Uint8Array) => btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join(""));

export function pawn({ moves = false } = {}): string {
  const places: number[] = [];
  const faces: number[] = [];
  const triangles: number[] = [];
  for (const [i, [r, y]] of PAWN.entries()) {
    const [r0, y0] = PAWN[Math.max(0, i - 1)]!;
    const [r1, y1] = PAWN[Math.min(PAWN.length - 1, i + 1)]!;
    const long = Math.hypot(y1 - y0, r0 - r1);
    for (let step = 0; step <= AROUND; step++) {
      const turn = (step / AROUND) * 2 * Math.PI;
      const [x, z] = [Math.cos(turn), Math.sin(turn)];
      places.push(r * x, y, r * z);
      faces.push(((y1 - y0) / long) * x, (r0 - r1) / long, ((y1 - y0) / long) * z);
    }
  }
  for (let ring = 0; ring < PAWN.length - 1; ring++) {
    for (let step = 0; step < AROUND; step++) {
      const at = ring * (AROUND + 1) + step;
      const above = at + AROUND + 1;
      triangles.push(at, above, at + 1, at + 1, above, above + 1);
    }
  }
  const parts = [new Float32Array(places), new Float32Array(faces), new Uint16Array(triangles)];
  if (moves) parts.push(new Float32Array([0, 1, 2]), new Float32Array([0, 0, 0, 0, 0.5, 0, 0, 0, 0]));
  const sizes = parts.map(({ byteLength }) => Math.ceil(byteLength / 4) * 4);
  const starts = sizes.map((_, i) => sizes.slice(0, i).reduce((sum, size) => sum + size, 0));
  const total = sizes.reduce((sum, size) => sum + size, 0);
  const accessors = [
    { bufferView: 0, componentType: FLOAT, type: "VEC3", count: places.length / 3, min: [-0.95, 0, -0.95], max: [0.95, 2.52, 0.95] },
    { bufferView: 1, componentType: FLOAT, type: "VEC3", count: faces.length / 3 },
    { bufferView: 2, componentType: SHORT, type: "SCALAR", count: triangles.length },
    { bufferView: 3, componentType: FLOAT, type: "SCALAR", count: 3, min: [0], max: [2] },
    { bufferView: 4, componentType: FLOAT, type: "VEC3", count: 3 },
  ].slice(0, parts.length);
  const about = {
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: [0] }],
    nodes: [{ mesh: 0, name: "Pawn" }],
    meshes: [{ primitives: [{ attributes: { POSITION: 0, NORMAL: 1 }, indices: 2, material: 0 }] }],
    materials: [{ doubleSided: true, pbrMetallicRoughness: { baseColorFactor: [0.55, 0.07, 0.05, 1], metallicFactor: 0.1, roughnessFactor: 0.35 } }],
    accessors,
    bufferViews: parts.map(({ byteLength }, i) => ({ buffer: 0, byteOffset: starts[i], byteLength })),
    buffers: [{ byteLength: total }],
    ...(moves && { animations: [{ channels: [{ sampler: 0, target: { node: 0, path: "translation" } }], samplers: [{ input: 3, output: 4 }] }] }),
  };
  const words = new TextEncoder().encode(JSON.stringify(about));
  const json = new Uint8Array(Math.ceil(words.length / 4) * 4).fill(0x20);
  json.set(words);
  const file = new Uint8Array(12 + 8 + json.length + 8 + total);
  const view = new DataView(file.buffer);
  [0x46546c67, 2, file.length, json.length, 0x4e4f534a].forEach((value, i) => view.setUint32(i * 4, value, true));
  file.set(json, 20);
  view.setUint32(20 + json.length, total, true);
  view.setUint32(24 + json.length, 0x004e4942, true);
  parts.forEach((part, i) => file.set(new Uint8Array(part.buffer), 28 + json.length + starts[i]!));
  return base64(file);
}
