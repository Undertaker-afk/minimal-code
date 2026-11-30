#!/usr/bin/env bun
/**
 * Offline mock of an OpenAI-compatible gateway for testing the harness without spending tokens.
 * Streams a fixed short answer and reports fixed usage (prompt 1000 / completion 50 / cached 200).
 *   MOCK_PORT=18999 bun bench/dev/mock-openai.ts
 *   bun bench/run.ts --agent omp --model mock-model --upstream http://127.0.0.1:18999 --prompts 01
 */
const port = Number(process.env.MOCK_PORT ?? 18999);
const usage = { prompt_tokens: 1000, completion_tokens: 50, total_tokens: 1050, prompt_tokens_details: { cached_tokens: 200 } };
Bun.serve({
  port, hostname: "127.0.0.1",
  async fetch(req) {
    const url = new URL(req.url);
    if (url.pathname.endsWith("/models")) return Response.json({ object: "list", data: [{ id: "mock-model", object: "model" }] });
    if (!url.pathname.endsWith("/chat/completions")) return new Response("not found", { status: 404 });
    const body: any = await req.json();
    if (process.env.MOCK_TRACE) console.error(JSON.stringify({ msgs: body.messages?.length, tools: body.tools?.length ?? 0, max: body.max_tokens ?? body.max_completion_tokens, sys: String(body.messages?.[0]?.content ?? "").slice(0, 90), last: String(body.messages?.at(-1)?.content ?? "").slice(0, 60) }));
    const names: string[] = (body.tools ?? []).map((t: any) => t.function?.name);
    if (process.env.MOCK_TRACE && names.length) console.error("tools:", names.join(","));
    const hasToolResult = (body.messages ?? []).some((m: any) => m.role === "tool");
    // First agentic turn: call a harmless read-only tool once, so tool attribution can be tested.
    const toolName = ["read", "bash"].find((n) => names.includes(n));
    const callTool = toolName && !hasToolResult;
    const toolArgs = toolName === "read" ? JSON.stringify({ path: "README.md" }) : JSON.stringify({ command: "ls" });
    const base = { id: "chatcmpl-mock", object: "chat.completion.chunk", created: 0, model: body.model };
    if (callTool && body.stream) {
      const tc = { ...base, choices: [{ index: 0, delta: { role: "assistant", tool_calls: [{ index: 0, id: "call_1", type: "function", function: { name: toolName, arguments: toolArgs } }] }, finish_reason: null }] };
      const end = { ...base, choices: [{ index: 0, delta: {}, finish_reason: "tool_calls" }] };
      const evs = [tc, end, ...(body.stream_options?.include_usage ? [{ ...base, choices: [], usage }] : [])];
      return new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("") + "data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
    }
    if (!body.stream) return Response.json({ ...base, object: "chat.completion", choices: [{ index: 0, message: { role: "assistant", content: "Mock: nothing done." }, finish_reason: "stop" }], usage });
    const events = [
      { ...base, choices: [{ index: 0, delta: { role: "assistant", content: "Mock: nothing done." }, finish_reason: null }] },
      { ...base, choices: [{ index: 0, delta: {}, finish_reason: "stop" }] },
      ...(body.stream_options?.include_usage ? [{ ...base, choices: [], usage }] : []),
    ];
    const text = events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("") + "data: [DONE]\n\n";
    return new Response(text, { headers: { "content-type": "text/event-stream" } });
  },
});
console.error(`mock-openai on :${port}`);
