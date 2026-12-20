const TURN = 2 * Math.PI;

const planet = ({ arc, body }, x, y, r) => {
  const rings = [[r * 2.08, r * 0.5], [r * 2.24, r * 0.58]];
  for (const [rx, ry] of rings) arc(x, y, rx, ry, Math.PI, TURN, 1.1);
  body("moon", x, y, r, { on: "banded" });
  for (const [rx, ry] of rings) arc(x, y, rx, ry, 0, Math.PI, 1.1);
  body("moon", x - r * 1.44, y + r * 0.42, r * 0.42, { lids: 0.1 });
  body("moon", x + r * 1.76, y - r * 0.3, r * 0.34, { lids: -1.5 });
};

export const anatomy = {
  wide: {
    size: [736, 408],
    paint(pen) {
      pen.body("sun", 262, 214, 78, { lids: 0.3, gaze: [0.05, 0.01] });
      planet(pen, 566, 214, 50);
      pen.stars([66, 150, 20], [58, 290, 16], [30, 40, 5], [700, 40, 6], [456, 84, 5], [706, 300, 5], [380, 380, 6], [40, 376, 4]);
    },
    leads: ["M236 156V56H222", "M250 266V350H238", "M318 172V44H330", "M566 186V114", "M546 246L506 326", "M590 242L636 326"],
    beams: [
      ["M96 142C122 136 144 144 164 156", 168, 158, 30], ["M160 262C140 280 116 288 94 288", 88, 288, 180],
      ["M356 178C386 164 408 166 436 182", 441, 185, 32], ["M438 256C410 272 386 270 362 255", 357, 252, 212],
    ],
    words: [
      { name: "Settings", text: "The same in every app", x: 32, y: 40, width: 184, height: 37, side: "end" },
      { name: "Your keys", text: "Lent, never shown", x: 336, y: 28, width: 170, height: 37, side: "start" },
      { name: "The list of threads", text: "Titles, states, what they used", x: 12, y: 334, width: 220, height: 37, side: "end" },
      { name: "Conversations", text: "Of its own threads", x: 476, y: 70, width: 180, height: 37, side: "middle" },
      { name: "Code", text: "Checkouts, worktrees", x: 418, y: 332, width: 156, height: 37, side: "middle" },
      { name: "Sign-ins", text: "The agents' own", x: 580, y: 332, width: 130, height: 37, side: "middle" },
      { name: "Your apps", x: 6, y: 176, width: 120, height: 20, side: "middle" },
      { say: "Ask", x: 100, y: 116, width: 60, height: 17, side: "middle" },
      { say: "Shows", x: 102, y: 290, width: 70, height: 17, side: "middle" },
      { say: "Orders", x: 360, y: 144, width: 76, height: 17, side: "middle" },
      { say: "What happened", x: 362, y: 280, width: 110, height: 17, side: "middle" },
    ],
  },
  narrow: {
    size: [350, 640],
    paint(pen) {
      pen.body("sun", 175, 236, 62, { lids: 0.3, gaze: [0.02, 0.05] });
      planet(pen, 175, 478, 44);
      pen.stars([150, 34, 18], [200, 38, 13], [30, 40, 5], [318, 60, 6], [40, 380, 5], [312, 374, 4], [22, 610, 5], [330, 600, 6]);
    },
    leads: ["M136 214L88 176", "M214 214L262 176", "M136 264L76 308", "M160 502L98 560", "M192 502L254 560", "M196 450L262 414"],
    beams: [["M163 92V138", 163, 144, 90], ["M187 142V96", 187, 90, -90], ["M163 334V412", 163, 418, 90], ["M187 418V338", 187, 332, -90]],
    words: [
      { name: "Settings", text: "The same in every app", x: 8, y: 118, width: 106, height: 54, side: "middle" },
      { name: "Your keys", text: "Lent, never shown", x: 238, y: 118, width: 106, height: 54, side: "middle" },
      { name: "The list of threads", text: "Titles, states", x: 0, y: 312, width: 112, height: 58, side: "middle" },
      { name: "Conversations", text: "Of its own threads", x: 212, y: 374, width: 134, height: 37, side: "middle" },
      { name: "Code", text: "Checkouts, worktrees", x: 14, y: 564, width: 150, height: 37, side: "middle" },
      { name: "Sign-ins", text: "The agents' own", x: 196, y: 564, width: 140, height: 37, side: "middle" },
      { name: "Your apps", x: 115, y: 60, width: 120, height: 20, side: "middle" },
      { say: "Ask", x: 95, y: 104, width: 58, height: 17, side: "end" },
      { say: "Shows", x: 197, y: 104, width: 58, height: 17, side: "start" },
      { say: "Orders", x: 85, y: 366, width: 68, height: 17, side: "end" },
      { say: "News", x: 197, y: 344, width: 68, height: 17, side: "start" },
    ],
  },
};
