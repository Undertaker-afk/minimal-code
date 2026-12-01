/**
 * Token attribution for the meter proxy (PLAN.md §2.6 / §13.1 categories), computed from request and
 * response bodies IN MEMORY ONLY. Only counts and tool names leave this module; no text, no headers.
 * Token counts are o200k estimates (gpt-tokenizer); provider-reported usage stays authoritative.
 */
import { encode } from "gpt-tokenizer/encoding/o200k_base";
import { createHash } from "node:crypto";

export const tok = (s: unknown): number => {
  if (s === undefined || s === null) return 0;
  const text = typeof s === "string" ? s : JSON.stringify(s);
  if (!text) return 0;
  try { return encode(text).length; } catch { return Math.ceil(text.length / 4); }
};

export interface RequestShape {
  api: "chat" | "anthropic" | "responses" | "other";
  system: number; // system / developer / instructions tokens  (preamble)
  tools: number; // tool definitions tokens                     (preamble, §7.9 diet)
  toolCount: number;
  messages: number; // all conversation items
  messageCount: number;
  user: number;
  assistant: number; // model-written text + tool-call args being replayed
  toolResults: number;
  toolResultsByName: Record<string, number>;
  newTokens: number; // conversation tokens never sent before through this proxy
  replayTokens: number; // conversation tokens re-sent (the "re-read" share, §2.3)
  maxTokens?: number;
}

const seen = new Set<string>();
/** Forget which conversation items were already sent (call between episodes). */
export const resetSeen = () => seen.clear();
const h = (v: unknown) => createHash("sha1").update(JSON.stringify(v)).digest("base64");

function textOf(content: unknown): string {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) return content.map((c: any) => (typeof c === "string" ? c : c?.text ?? c?.content ?? (c?.input ? JSON.stringify(c.input) : ""))).map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join("\n");
  return content ? JSON.stringify(content) : "";
}

export function analyzeRequest(path: string, body: any): RequestShape | null {
  if (!body || typeof body !== "object") return null;
  const r: RequestShape = { api: "other", system: 0, tools: 0, toolCount: 0, messages: 0, messageCount: 0, user: 0, assistant: 0, toolResults: 0, toolResultsByName: {}, newTokens: 0, replayTokens: 0 };
  r.maxTokens = body.max_tokens ?? body.max_completion_tokens ?? body.max_output_tokens;
  if (Array.isArray(body.tools)) { r.tools = tok(body.tools); r.toolCount = body.tools.length; }
  const idToName = new Map<string, string>();
  const addResult = (name: string, n: number) => { r.toolResults += n; r.toolResultsByName[name] = (r.toolResultsByName[name] ?? 0) + n; };
  const count = (item: unknown, n: number) => {
    r.messages += n; r.messageCount++;
    const k = h(item);
    if (seen.has(k)) r.replayTokens += n; else { r.newTokens += n; seen.add(k); }
  };

  if (path.endsWith("/chat/completions") && Array.isArray(body.messages)) {
    r.api = "chat";
    for (const m of body.messages) {
      if (m.role === "system" || m.role === "developer") { r.system += tok(textOf(m.content)); continue; }
      let n = tok(textOf(m.content));
      if (m.role === "assistant") {
        for (const c of m.tool_calls ?? []) { idToName.set(c.id, c.function?.name ?? "?"); n += tok(c.function?.arguments ?? ""); }
        n += tok(m.reasoning_content ?? "");
        r.assistant += n;
      } else if (m.role === "tool") addResult(idToName.get(m.tool_call_id) ?? m.name ?? "?", n);
      else r.user += n;
      count(m, n);
    }
  } else if (path.endsWith("/messages") && Array.isArray(body.messages)) {
    r.api = "anthropic";
    r.system = tok(textOf(body.system));
    for (const m of body.messages) {
      const blocks = typeof m.content === "string" ? [{ type: "text", text: m.content }] : m.content ?? [];
      let n = 0;
      for (const b of blocks) {
        if (b.type === "tool_use") { idToName.set(b.id, b.name); const t = tok(b.input); n += t; r.assistant += t; }
        else if (b.type === "tool_result") { const t = tok(textOf(b.content)); n += t; addResult(idToName.get(b.tool_use_id) ?? "?", t); }
        else { const t = tok(b.text ?? b.thinking ?? ""); n += t; if (m.role === "assistant") r.assistant += t; else r.user += t; }
      }
      count(m, n);
    }
  } else if (path.endsWith("/responses")) {
    r.api = "responses";
    r.system = tok(body.instructions ?? "");
    const input = typeof body.input === "string" ? [{ role: "user", content: body.input }] : body.input ?? [];
    for (const it of input) {
      let n: number;
      if (it.type === "function_call") { idToName.set(it.call_id, it.name); n = tok(it.arguments); r.assistant += n; }
      else if (it.type === "function_call_output") { n = tok(it.output); addResult(idToName.get(it.call_id) ?? "?", n); }
      else if (it.role === "system" || it.role === "developer") { r.system += tok(textOf(it.content)); continue; }
      else { n = tok(textOf(it.content)); if (it.role === "assistant") r.assistant += n; else r.user += n; }
      count(it, n);
    }
  } else return null;
  return r;
}

export interface ResponseShape {
  text: number; // visible output text (estimate)
  reasoning: number; // reasoning/thinking text (estimate, when the provider streams it)
  toolArgs: number; // tool-call argument tokens (estimate) — the edit payload cost (§5.4)
  toolCalls: Record<string, { n: number; argTok: number }>;
}

/** Collects the response side from parsed events (SSE events or one JSON body). */
export class ResponseCollector {
  private text = "";
  private reasoning = "";
  private calls = new Map<string, { name: string; args: string }>();
  push(ev: any) {
    if (!ev || typeof ev !== "object") return;
    // OpenAI chat (stream + non-stream)
    for (const ch of ev.choices ?? []) {
      const d = ch.delta ?? ch.message ?? {};
      if (typeof d.content === "string") this.text += d.content;
      if (typeof d.reasoning_content === "string") this.reasoning += d.reasoning_content;
      if (typeof d.reasoning === "string") this.reasoning += d.reasoning;
      for (const tc of d.tool_calls ?? []) {
        const key = `c${tc.index ?? tc.id}`;
        const c = this.calls.get(key) ?? { name: "?", args: "" };
        if (tc.function?.name) c.name = tc.function.name;
        if (tc.function?.arguments) c.args += tc.function.arguments;
        this.calls.set(key, c);
      }
    }
    // Anthropic
    if (ev.type === "content_block_start" && ev.content_block?.type === "tool_use") this.calls.set(`a${ev.index}`, { name: ev.content_block.name, args: "" });
    if (ev.type === "content_block_delta") {
      const d = ev.delta ?? {};
      if (d.type === "text_delta") this.text += d.text;
      if (d.type === "thinking_delta") this.reasoning += d.thinking;
      if (d.type === "input_json_delta") { const c = this.calls.get(`a${ev.index}`); if (c) c.args += d.partial_json; }
    }
    if (ev.type === "message" && Array.isArray(ev.content)) {
      ev.content.forEach((b: any, i: number) => {
        if (b.type === "text") this.text += b.text;
        if (b.type === "thinking") this.reasoning += b.thinking;
        if (b.type === "tool_use") this.calls.set(`a${i}`, { name: b.name, args: JSON.stringify(b.input) });
      });
    }
    // OpenAI responses
    if (ev.type === "response.output_text.delta") this.text += ev.delta ?? "";
    if (ev.type === "response.reasoning_summary_text.delta" || ev.type === "response.reasoning_text.delta") this.reasoning += ev.delta ?? "";
    if (ev.type === "response.output_item.added" && ev.item?.type === "function_call") this.calls.set(`r${ev.output_index}`, { name: ev.item.name, args: "" });
    if (ev.type === "response.function_call_arguments.delta") { const c = this.calls.get(`r${ev.output_index}`); if (c) c.args += ev.delta ?? ""; }
  }
  result(): ResponseShape {
    const toolCalls: ResponseShape["toolCalls"] = {};
    let toolArgs = 0;
    for (const c of this.calls.values()) {
      const t = tok(c.args);
      toolArgs += t;
      const e = (toolCalls[c.name] ??= { n: 0, argTok: 0 });
      e.n++; e.argTok += t;
    }
    return { text: tok(this.text), reasoning: tok(this.reasoning), toolArgs, toolCalls };
  }
}
