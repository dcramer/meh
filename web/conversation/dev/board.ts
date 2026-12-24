const PINS = Array.from({ length: 11 }, (_, i) => i);
const LAYERS: Record<string, string> = {
  Copper: `<g fill="none" stroke="#5fa37f" stroke-width="3">${PINS.map((i) => `<path d="M250 ${82 + i * 17} H${170 + (i % 4) * 14} L${150 + (i % 4) * 14} ${(i % 2 ? 102 : 62) + i * 17} H112"/><path d="M390 ${82 + i * 17} H${430 + (i % 5) * 9} L${455 + (i % 5) * 9} ${(i % 2 ? 100 : 64) + i * 17} H528"/>`).join("")}</g>`,
  Pads: `<g fill="#d8b25a">${PINS.map((i) => `<rect x="238" y="${77 + i * 17}" width="18" height="8"/><rect x="384" y="${77 + i * 17}" width="18" height="8"/><rect x="100" y="${(i % 2 ? 97 : 57) + i * 17}" width="14" height="10"/><rect x="526" y="${(i % 2 ? 95 : 59) + i * 17}" width="14" height="10"/>`).join("")}</g>`,
  Parts: '<rect x="256" y="68" width="128" height="196" rx="4" fill="#232529"/><circle cx="272" cy="84" r="5" fill="#4a4d53"/><text x="320" y="172" fill="#b9bbc0" font-family="sans-serif" font-size="15" text-anchor="middle">RP2350</text><rect x="300" y="22" width="40" height="28" rx="3" fill="#b9bbc0"/>',
};
const around = (inside: string) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="60 10 520 300" width="1040" height="600"><rect x="70" y="20" width="500" height="280" rx="14" fill="#1f5b46"/>${inside}</svg>`;

export const layers = JSON.stringify(LAYERS);
export const boardStill = around(Object.values(LAYERS).join(""));

export const boardPage = (knowsCards: boolean) => `<!doctype html><meta charset="utf-8"><style>
html,body{height:100%;margin:0}body{font:13px sans-serif;position:relative}svg{position:absolute;inset:0;width:100%;height:100%}
nav{position:absolute;right:8px;bottom:8px;display:flex;gap:4px}button{font:inherit;border:0;border-radius:6px;padding:6px 10px;background:#8883;color:inherit}button[aria-pressed=false]{opacity:.5}</style><main></main><nav></nav>
<script>
const CARD="tools.meh/card";let next=1;const waiting=new Map();
const send=(m)=>parent.postMessage({jsonrpc:"2.0",...m},"*");
const ask=(method,params)=>new Promise((r)=>{const id=next++;waiting.set(id,r);send({id,method,params})});
const read=({text,blob})=>text??(typeof blob==="string"?atob(blob):new TextDecoder().decode(blob));
addEventListener("message",async({data:m})=>{
 if(m.id!==undefined&&!m.method){waiting.get(m.id)?.(m.result);return}
 if(m.method==="ui/resource-teardown")send({id:m.id,result:{}});
 if(m.method!=="ui/notifications/tool-result")return;
 const {contents:[its]}=await ask("resources/read",{uri:m.params._meta[CARD].file});
 window.came="text" in its?"text":typeof its.blob==="string"?"base64":its.blob.constructor.name;
 const layers=JSON.parse(read(its)),off=new Set();
 const draw=()=>{document.querySelector("main").innerHTML='${around("X")}'.replace("X",Object.entries(layers).filter(([name])=>!off.has(name)).map(([,shapes])=>shapes).join(""))};
 for(const name of Object.keys(layers)){const b=document.createElement("button");b.textContent=name;b.ariaPressed=true;b.onclick=()=>{off.delete(name)||off.add(name);b.ariaPressed=!off.has(name);draw()};document.querySelector("nav").append(b)}
 draw();${knowsCards ? 'send({method:"tools.meh/shown"});' : ""}
});
ask("ui/initialize",{appInfo:{name:"board",version:"1"},appCapabilities:${knowsCards ? "{experimental:{[CARD]:{}}}" : "{}"},protocolVersion:"2026-01-26"}).then(({hostContext})=>{document.body.style.color=hostContext.theme==="dark"?"#e4e4e6":"#222";send({method:"ui/notifications/initialized"})});
</script>`;
