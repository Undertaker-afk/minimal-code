#!/usr/bin/env bun
/**
 * Token meter: a transparent HTTP proxy between a coding agent and an
 * OpenAI/Anthropic-compatible gateway. Every response is forwarded unchanged;
 * token usage found in it (JSON body or SSE stream) is appended to a JSONL log.
 *
 * env: METER_UPSTREAM (default https://ai.tnt-flo.fyi), METER_PORT (default 18080),
 *      METER_LOG (JSONL output file, required)
 *
 * It never logs request or response bodies or headers (API keys stay out of logs). Bodies are only
 * inspected in memory to attribute tokens (see attribution.ts); only counts and tool names are logged.
 */
import { appendFileSync } from "node:fs";
import { analyzeRequest, resetSeen, ResponseCollector } from "./attribution";

const upstream = (process.env.METER_UPSTREAM ?? "https://ai.tnt-flo.fyi").replace(/\/$/, "");
const port = Number(process.env.METER_PORT ?? 18080);
const logFile = process.env.METER_LOG;
if (!logFile) throw new Error("METER_LOG is required");

export interface Usage {
  input: number; // prompt tokens incl. cached
  output: number; // completion tokens incl. reasoning
  cacheRead: number;
  cacheWrite: number;
  reasoning: number;
}

const zero = (): Usage => ({ input: 0, output: 0, cacheRead: 0, cacheWrite: 0, reasoning: 0 });
const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : 0);

/** Normalize OpenAI chat, OpenAI responses and Anthropic usage objects. Returns null if none. */
export function normalizeUsage(u: any): Usage | null {
  if (!u || typeof u !== "object") return null;
  const r = zero();
  if ("prompt_tokens" in u || "completion_tokens" in u) {
    r.input = num(u.prompt_tokens);
    r.output = num(u.completion_tokens);
    r.cacheRead = num(u.prompt_tokens_details?.cached_tokens) || num(u.prompt_cache_hit_tokens);
    r.reasoning = num(u.completion_tokens_details?.reasoning_tokens);
    return r;
  }
  if ("input_tokens" in u || "output_tokens" in u) {
    r.output = num(u.output_tokens);
    r.reasoning = num(u.output_tokens_details?.reasoning_tokens);
    if ("cache_read_input_tokens" in u || "cache_creation_input_tokens" in u) {
      // Anthropic: input_tokens excludes cache reads/writes
      r.cacheRead = num(u.cache_read_input_tokens);
      r.cacheWrite = num(u.cache_creation_input_tokens);
      r.input = num(u.input_tokens) + r.cacheRead + r.cacheWrite;
    } else {
      r.input = num(u.input_tokens);
      r.cacheRead = num(u.input_tokens_details?.cached_tokens);
    }
    return r;
  }
  return null;
}

/** Pull usage out of one parsed JSON document (non-stream body or one SSE event). */
export function usageFromEvent(ev: any): { usage: Usage; model?: string; partial?: "anthropic-start" | "anthropic-delta" } | null {
  if (!ev || typeof ev !== "object") return null;
  if (ev.type === "message_start" && ev.message?.usage) {
    const u = normalizeUsage(ev.message.usage);
    return u ? { usage: u, model: ev.message.model, partial: "anthropic-start" } : null;
  }
  if (ev.type === "message_delta" && ev.usage) {
    const u = normalizeUsage(ev.usage);
    return u ? { usage: u, partial: "anthropic-delta" } : null;
  }
  if (ev.type === "response.completed" && ev.response?.usage) {
    const u = normalizeUsage(ev.response.usage);
    return u ? { usage: u, model: ev.response.model } : null;
  }
  if (ev.usage) {
    const u = normalizeUsage(ev.usage);
    return u ? { usage: u, model: ev.model } : null;
  }
  return null;
}

function record(entry: Record<string, unknown>) {
  appendFileSync(logFile!, JSON.stringify({ ts: new Date().toISOString(), ...entry }) + "\n");
}

/** Accumulates usage across SSE events of one response. */
class StreamMeter {
  usage: Usage | null = null;
  collector = new ResponseCollector();
  model?: string;
  private buf = "";
  private dec = new TextDecoder();
  push(chunk: Uint8Array) {
    this.buf += this.dec.decode(chunk, { stream: true });
    let i;
    while ((i = this.buf.indexOf("\n")) !== -1) {
      const line = this.buf.slice(0, i).trim();
      this.buf = this.buf.slice(i + 1);
      if (!line.startsWith("data:")) continue;
      const data = line.slice(5).trim();
      if (!data || data === "[DONE]") continue;
      let ev: any;
      try { ev = JSON.parse(data); } catch { continue; }
      this.collector.push(ev);
      const hit = usageFromEvent(ev);
      if (!hit) continue;
      if (hit.model) this.model = hit.model;
      if (hit.partial === "anthropic-delta" && this.usage) {
        // Anthropic sends final output tokens in message_delta; input stays from message_start
        this.usage.output = hit.usage.output || this.usage.output;
        if (hit.usage.cacheRead || hit.usage.cacheWrite) {
          this.usage.cacheRead = hit.usage.cacheRead; this.usage.cacheWrite = hit.usage.cacheWrite;
          this.usage.input = hit.usage.input;
        }
      } else {
        this.usage = hit.usage; // OpenAI sends cumulative usage in the last chunk
      }
    }
  }
}

const HOP = ["host", "connection", "content-length", "accept-encoding", "transfer-encoding"];

const server = Bun.serve({
  port,
  hostname: "127.0.0.1",
  idleTimeout: 255,
  async fetch(req) {
    const url = new URL(req.url);
    if (url.pathname === "/__meter/health") return new Response("ok");
    if (url.pathname === "/__meter/reset" && req.method === "POST") { resetSeen(); return new Response("ok"); }
    if (url.pathname === "/__meter/shutdown" && req.method === "POST") {
      setTimeout(() => { server.stop(true); process.exit(0); }, 50);
      return new Response("bye");
    }
    const headers = new Headers(req.headers);
    for (const h of HOP) headers.delete(h);
    let body: BodyInit | undefined = req.method === "GET" || req.method === "HEAD" ? undefined : await req.arrayBuffer();
    let reqModel: string | undefined;
    let shape: ReturnType<typeof analyzeRequest> = null;
    // Ask OpenAI-style streams to include usage in the final chunk.
    if (body && (headers.get("content-type") ?? "").includes("json")) {
      try {
        const j = JSON.parse(new TextDecoder().decode(body as ArrayBuffer));
        reqModel = j.model;
        try { shape = analyzeRequest(url.pathname, j); } catch {}
        if (j.stream === true && url.pathname.endsWith("/chat/completions")) {
          j.stream_options = { ...(j.stream_options ?? {}), include_usage: true };
          body = JSON.stringify(j);
        }
      } catch {}
    }
    const started = Date.now();
    let res: Response;
    try {
      res = await fetch(upstream + url.pathname + url.search, { method: req.method, headers, body, redirect: "manual" });
    } catch (e) {
      record({ path: url.pathname, model: reqModel, status: 0, error: String(e), ms: Date.now() - started });
      return new Response(JSON.stringify({ error: { message: "meter proxy: upstream unreachable" } }), { status: 502 });
    }
    const outHeaders = new Headers(res.headers);
    outHeaders.delete("content-encoding");
    outHeaders.delete("content-length");
    const metered = req.method === "POST";
    if (!metered || !res.body) return new Response(res.body, { status: res.status, headers: outHeaders });

    const isStream = (res.headers.get("content-type") ?? "").includes("event-stream");
    const meter = new StreamMeter();
    const chunks: Uint8Array[] = [];
    let ttftMs: number | undefined;
    const finish = () => {
      let usage = meter.usage, model = meter.model;
      if (!isStream) {
        try {
          const doc = JSON.parse(new TextDecoder().decode(Buffer.concat(chunks)).trim());
          meter.collector.push(doc);
          const hit = usageFromEvent(doc);
          if (hit) { usage = hit.usage; model = hit.model; }
        } catch {}
      }
      const out = meter.collector.result();
      record({ path: url.pathname, model: model ?? reqModel, status: res.status, stream: isStream, ms: Date.now() - started, ttftMs, usage, req: shape, res: out });
    };
    const ts = new TransformStream<Uint8Array, Uint8Array>({
      transform(chunk, ctl) {
        ttftMs ??= Date.now() - started;
        if (isStream) meter.push(chunk); else chunks.push(chunk);
        ctl.enqueue(chunk);
      },
      flush: finish,
    });
    return new Response(res.body.pipeThrough(ts), { status: res.status, headers: outHeaders });
  },
});
for (const sig of ["SIGTERM", "SIGINT", "SIGHUP"] as const) process.on(sig, () => { server.stop(true); process.exit(0); });
console.error(`meter-proxy :${port} -> ${upstream}, log ${logFile}`);
