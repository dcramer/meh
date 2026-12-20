import type { Block, Event } from "../src/proto.ts";

const isLeftOut = (block: Block) => (block.type === "text" ? block.text.trim() !== "" : block.type === "structured");

function emptied(block: Block): Block {
  if (block.type === "text") return { type: "text", text: "" };
  return block.type === "structured" ? { type: "structured", value: null } : block;
}

export function inBrief(event: Event): Event {
  if (event.kind !== "step" || !(event.brief || event.result?.some(isLeftOut))) return event;
  const { is_gone: _, is_cut: __, ...brief } = event.brief ?? {};
  return { ...event, brief, ...(event.result && { result: event.result.map(emptied) }) };
}
