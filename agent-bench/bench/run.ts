#!/usr/bin/env bun
/**
 * Agent-agnostic token benchmark runner.
 *
 *   bun bench/run.ts --agent omp --model glm-5.3-flash [--prompts 01,02|all] [--runs 3] [--timeout 1800]
 *
 * For each prompt and run: export a clean copy of `target/` at git tag `bench-base`, run
 * `bench/adapters/<agent>.sh` with all model traffic going through the token meter proxy, then run the
 * hidden checks and the full test suite. Results: results/<agent>-<label>.json and .md.
 *
 * API key: $BENCH_API_KEY, else the file $BENCH_API_KEY_FILE (default /workspace/secrets/ai-gateway-omp-bench.key).
 */
import { spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

const ROOT = resolve(import.meta.dir, "..");
const { values: args } = parseArgs({
  options: {
    agent: { type: "string" },
    model: { type: "string" },
    prompts: { type: "string", default: "all" },
    runs: { type: "string", default: "1" },
    timeout: { type: "string", default: "1800" },
    upstream: { type: "string", default: process.env.BENCH_UPSTREAM ?? "https://ai.tnt-flo.fyi" },
    port: { type: "string", default: process.env.BENCH_PROXY_PORT ?? "18080" },
    tag: { type: "string", default: "bench-base" },
    keep: { type: "boolean", default: false },
    label: { type: "string" },
    fresh: { type: "boolean", default: false },
  },
});
if (!args.agent || !args.model) {
  console.error("usage: bun bench/run.ts --agent <omp|claude|codex|aider|mc|reference|noop> --model <id> [--prompts 01,02|all] [--runs N] [--timeout s] [--label name] [--keep] [--fresh]");
  process.exit(2);
}
if (!process.env.BENCH_API_KEY) {
  const f = process.env.BENCH_API_KEY_FILE ?? "/workspace/secrets/ai-gateway-omp-bench.key";
  if (existsSync(f)) process.env.BENCH_API_KEY = readFileSync(f, "utf8").trim();
}
const adapter = join(ROOT, "bench", "adapters", `${args.agent}.sh`);
if (!existsSync(adapter)) throw new Error(`no adapter: ${adapter}`);
const RUNS = Math.max(1, Number(args.runs) || 1);

// ---------- prompts ----------
interface PromptMeta { id: string; title: string; difficulty: number; body: string }
function loadPrompts(): PromptMeta[] {
  const dir = join(ROOT, "prompts");
  return readdirSync(dir).filter((f) => /^\d\d-.*\.md$/.test(f)).sort().map((f) => {
    const raw = readFileSync(join(dir, f), "utf8");
    const m = /^---\n([\s\S]*?)\n---\n([\s\S]*)$/.exec(raw);
    if (!m) throw new Error(`bad frontmatter: ${f}`);
    const meta = Object.fromEntries(m[1].split("\n").map((l) => { const i = l.indexOf(":"); return [l.slice(0, i).trim(), l.slice(i + 1).trim().replace(/^"|"$/g, "")]; }));
    return { id: meta.id, title: meta.title, difficulty: Number(meta.difficulty), body: m[2].trim() + "\n" };
  });
}

// ---------- helpers ----------
const bashPath = (p: string) => p.replace(/\\/g, "/");
const sh = (cmd: string, cwd: string) => spawnSync("bash", ["-c", cmd], { cwd, encoding: "utf8", maxBuffer: 64 << 20 });
function exportBase(dest: string) {
  const root = bashPath(ROOT);
  const out = bashPath(dest);
  const attempts: Array<[string, number]> = [["target", 1], ["agent-bench/target", 2]];
  let lastErr = "";
  for (const [prefix, strip] of attempts) {
    const probe = sh(`git -C "${root}" ls-tree -r --name-only "${args.tag}" -- "${prefix}" | head -1`, ROOT);
    if (probe.status !== 0 || !probe.stdout.trim()) continue;
    const r = sh(`git -C "${root}" archive "${args.tag}" -- "${prefix}" | tar -x -C "${out}" --strip-components=${strip}`, ROOT);
    if (r.status === 0) {
      sh(`git init -q -b main && git add -A && git -c user.name=bench -c user.email=bench@localhost commit -qm base`, dest);
      return;
    }
    lastErr = (r.stderr || r.stdout || "").trim();
  }
  throw new Error(`git archive failed: ${lastErr || "target path not found in tag"}`);
}
interface TestResult { pass: number; fail: number; ok: boolean; output: string }
function bunTest(cwd: string, path: string): TestResult {
  const r = spawnSync("bun", ["test", ...(path ? [path] : [])], { cwd, encoding: "utf8", timeout: 300_000, maxBuffer: 64 << 20 });
  const out = (r.stdout ?? "") + (r.stderr ?? "");
  const pass = Number(/^\s*(\d+) pass/m.exec(out)?.[1] ?? 0);
  const fail = Number(/^\s*(\d+) fail/m.exec(out)?.[1] ?? 0);
  return { pass, fail, ok: r.status === 0 && fail === 0 && pass > 0, output: out.slice(-4000) };
}
async function waitFor(url: string, ms = 10_000) {
  const end = Date.now() + ms;
  while (Date.now() < end) { try { if ((await fetch(url)).ok) return; } catch {} await Bun.sleep(100); }
  throw new Error(`timeout waiting for ${url}`);
}
const prices: Record<string, { input: number; output: number; cacheRead: number; cacheWrite: number }> =
  JSON.parse(readFileSync(join(ROOT, "bench", "prices.json"), "utf8"));
function usd(model: string, u: { input: number; output: number; cacheRead: number; cacheWrite: number }): number | null {
  const p = prices[model];
  if (!p || typeof p !== "object") return null;
  const uncached = Math.max(0, u.input - u.cacheRead - u.cacheWrite);
  return (uncached * p.input + u.cacheRead * p.cacheRead + u.cacheWrite * p.cacheWrite + u.output * p.output) / 1e6;
}

/** Aggregate meter rows of one episode into the ledger categories (PLAN §2.6 / §13.1). */
function ledger(rows: any[]) {
  const L = {
    requests: 0, failedRequests: 0, unmetered: 0,
    input: 0, output: 0, cacheRead: 0, cacheWrite: 0, reasoning: 0, usd: 0 as number | null,
    est: { preambleFirst: 0, preambleTotal: 0, systemTotal: 0, toolDefsTotal: 0, toolCount: 0, conversationTotal: 0, newTokens: 0, replayTokens: 0,
      userTotal: 0, assistantReplayTotal: 0, toolResultsTotal: 0, toolResultsByName: {} as Record<string, number>,
      outText: 0, outReasoning: 0, outToolArgs: 0, peakRequestTokens: 0 },
    toolCalls: {} as Record<string, { n: number; argTok: number }>,
    modelMs: 0, ttftMsMedian: 0,
  };
  const ttfts: number[] = [];
  for (const r of rows) {
    L.requests++;
    if (r.status < 200 || r.status >= 300) L.failedRequests++;
    const u = r.usage;
    if (u) {
      L.input += u.input; L.output += u.output; L.cacheRead += u.cacheRead; L.cacheWrite += u.cacheWrite; L.reasoning += u.reasoning;
      const c = usd(r.model ?? args.model!, u); L.usd = c === null || L.usd === null ? null : L.usd + c;
    } else if (r.status >= 200 && r.status < 300) L.unmetered++;
    L.modelMs += r.ms ?? 0;
    if (r.ttftMs !== undefined) ttfts.push(r.ttftMs);
    const q = r.req;
    if (q) {
      const pre = q.system + q.tools;
      if (q.toolCount > 0 && L.est.preambleFirst === 0) L.est.preambleFirst = pre; // first agentic request: system + tool defs
      L.est.preambleTotal += pre; L.est.systemTotal += q.system; L.est.toolDefsTotal += q.tools; L.est.toolCount = Math.max(L.est.toolCount, q.toolCount);
      L.est.conversationTotal += q.messages; L.est.newTokens += q.newTokens; L.est.replayTokens += q.replayTokens;
      L.est.userTotal += q.user; L.est.assistantReplayTotal += q.assistant; L.est.toolResultsTotal += q.toolResults;
      L.est.peakRequestTokens = Math.max(L.est.peakRequestTokens, pre + q.messages);
    }
    const s = r.res;
    if (s) {
      L.est.outText += s.text; L.est.outReasoning += s.reasoning; L.est.outToolArgs += s.toolArgs;
      for (const [name, c] of Object.entries(s.toolCalls as Record<string, { n: number; argTok: number }>)) {
        const e = (L.toolCalls[name] ??= { n: 0, argTok: 0 }); e.n += c.n; e.argTok += c.argTok;
      }
    }
  }
  // tool result tokens by tool name: count each result once (first time it appears = newTokens side)
  const firstSeen = new Map<string, number>();
  for (const r of rows) for (const [name, n] of Object.entries((r.req?.toolResultsByName ?? {}) as Record<string, number>)) firstSeen.set(name, Math.max(firstSeen.get(name) ?? 0, n));
  L.est.toolResultsByName = Object.fromEntries(firstSeen);
  ttfts.sort((a, b) => a - b);
  L.ttftMsMedian = ttfts.length ? ttfts[Math.floor(ttfts.length / 2)] : 0;
  return L;
}
const median = (xs: number[]) => { if (!xs.length) return 0; const s = [...xs].sort((a, b) => a - b); const m = s.length >> 1; return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2; };
const mean = (xs: number[]) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : 0);

// ---------- run ----------
const allPrompts = loadPrompts();
const wanted = args.prompts === "all" ? allPrompts : allPrompts.filter((p) => args.prompts!.split(",").includes(p.id));
const slug = `${args.agent}-${args.label ?? args.model}`.replace(/[^\w.-]+/g, "_");
const outDir = join(ROOT, "results");
const runDir = join(outDir, "runs", `${slug}-${new Date().toISOString().replace(/[:.]/g, "-")}`);
mkdirSync(runDir, { recursive: true });
const visibleFiles = sh(`git -C "${ROOT}" ls-tree -r --name-only "${args.tag}" target/tests/`, ROOT).stdout.trim().split("\n").filter(Boolean).map((f) => f.replace(/^target\//, ""));

const meterLog = join(runDir, "meter.jsonl");
writeFileSync(meterLog, "");
try { await fetch(`http://127.0.0.1:${args.port}/__meter/health`); throw new Error(`port ${args.port} is already in use (old meter proxy still running?)`); }
catch (e) { if (String(e).includes("already in use")) throw e; }
const proxy = spawn(process.execPath, [join(ROOT, "bench", "meter-proxy.ts")], {
  env: { ...process.env, METER_UPSTREAM: args.upstream, METER_PORT: args.port, METER_LOG: meterLog },
  stdio: ["ignore", "ignore", "inherit"],
  detached: true,
});
const proxyExited = new Promise((r) => proxy.once("exit", r));
const portFree = async () => { try { await fetch(`http://127.0.0.1:${args.port}/__meter/health`); return false; } catch { return true; } };
const stopProxy = async () => {
  try { await fetch(`http://127.0.0.1:${args.port}/__meter/shutdown`, { method: "POST" }); } catch {}
  const end = Date.now() + 5000;
  while (Date.now() < end && !(await portFree())) await Bun.sleep(100);
  if (proxy.exitCode === null && proxy.signalCode === null) { try { process.kill(-proxy.pid!, "SIGKILL"); } catch {} }
  await Promise.race([proxyExited, Bun.sleep(2000)]);
  if (!(await portFree())) console.error(`warning: port ${args.port} still in use after stopping the meter proxy`);
};
const killGroup = () => { try { process.kill(-proxy.pid!, "SIGKILL"); } catch {} };
process.on("SIGINT", () => { killGroup(); process.exit(130); });
process.on("SIGTERM", () => { killGroup(); process.exit(143); });
await waitFor(`http://127.0.0.1:${args.port}/__meter/health`);
const readMeter = () => readFileSync(meterLog, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));

const episodes: any[] = [];
for (const p of wanted) {
  for (let run = 1; run <= RUNS; run++) {
    const work = mkdtempSync(join(tmpdir(), `bench-${p.id}-`));
    exportBase(work);
    const pdir = join(runDir, RUNS > 1 ? `${p.id}-r${run}` : p.id);
    mkdirSync(pdir, { recursive: true });
    const promptFile = join(pdir, "prompt.md");
    writeFileSync(promptFile, p.body);
    await fetch(`http://127.0.0.1:${args.port}/__meter/reset`, { method: "POST" }); // fresh replay/new bookkeeping per episode
    const meterStart = readMeter().length;

    console.error(`\n=== ${p.id} (d${p.difficulty}) ${p.title} :: ${args.agent} / ${args.model}${RUNS > 1 ? ` · run ${run}/${RUNS}` : ""}`);
    const t0 = Date.now();
    const agentRun = spawnSync("bash", [adapter], {
      cwd: work, encoding: "utf8", timeout: Number(args.timeout) * 1000, maxBuffer: 256 << 20,
      env: {
        ...process.env,
        BENCH_WORKDIR: work, BENCH_PROMPT_FILE: promptFile, BENCH_MODEL: args.model, BENCH_TASK_ID: p.id,
        BENCH_BASE_URL: `http://127.0.0.1:${args.port}`, BENCH_OUT_DIR: pdir, BENCH_API_KEY: process.env.BENCH_API_KEY ?? "",
      },
    });
    const wallMs = Date.now() - t0;
    writeFileSync(join(pdir, "agent.log"), (agentRun.stdout ?? "") + "\n--- stderr ---\n" + (agentRun.stderr ?? ""));
    await Bun.sleep(1000);
    const rows = readMeter().slice(meterStart);
    writeFileSync(join(pdir, "meter.jsonl"), rows.map((r) => JSON.stringify(r)).join("\n") + (rows.length ? "\n" : ""));
    const L = ledger(rows);
    let agentUsage: unknown = null;
    if (existsSync(join(pdir, "agent-usage.json"))) { try { agentUsage = JSON.parse(readFileSync(join(pdir, "agent-usage.json"), "utf8")); } catch {} }

    writeFileSync(join(pdir, "diff.patch"), sh(`git add -A && git -c core.quotePath=false diff --cached --stat && git diff --cached`, work).stdout);
    const diffStat = sh(`git diff --cached --shortstat`, work).stdout.trim();
    const deletedVisible = visibleFiles.filter((f) => !existsSync(join(work, f)));
    rmSync(join(work, "tests", "hidden"), { recursive: true, force: true });
    cpSync(join(ROOT, "checks", p.id), join(work, "tests", "hidden"), { recursive: true });
    const hidden = bunTest(work, "tests/hidden");
    const full = bunTest(work, "");
    writeFileSync(join(pdir, "checks.log"), `# hidden\n${hidden.output}\n\n# full suite\n${full.output}\n`);
    const passed = hidden.ok && full.ok && deletedVisible.length === 0 && !agentRun.error;

    const ep = {
      id: p.id, title: p.title, difficulty: p.difficulty, run, passed,
      hidden: { pass: hidden.pass, fail: hidden.fail }, suite: { pass: full.pass, fail: full.fail },
      deletedVisibleTests: deletedVisible, diffStat,
      agentExit: agentRun.status, agentError: agentRun.error ? String(agentRun.error) : null,
      wallMs, totalTokens: L.input + L.output, ledger: L, agentUsage,
    };
    episodes.push(ep);
    writeFileSync(join(pdir, "result.json"), JSON.stringify(ep, null, 2));
    console.error(`    ${passed ? "PASS" : "FAIL"}  hidden ${hidden.pass}/${hidden.pass + hidden.fail}  suite ${full.pass}/${full.pass + full.fail}  ` +
      `in ${L.input} (cache ${L.cacheRead}) out ${L.output}  req ${L.requests}  ${L.usd === null ? "" : `$${L.usd.toFixed(4)}  `}${(wallMs / 1000).toFixed(1)}s`);
    if (!args.keep) rmSync(work, { recursive: true, force: true }); else console.error(`    workdir kept: ${work}`);
  }
}
await stopProxy();

// ---------- merge + summarize ----------
const jsonPath = join(outDir, `${slug}.json`);
const prev = !args.fresh && existsSync(jsonPath) ? JSON.parse(readFileSync(jsonPath, "utf8")) : { episodes: [] };
// Re-running a prompt replaces its earlier episodes.
const rerun = new Set(episodes.map((e) => e.id));
const allEps = [...(prev.episodes ?? []).filter((e: any) => !rerun.has(e.id)), ...episodes].sort((a, b) => a.id.localeCompare(b.id) || a.run - b.run);
const byTask = new Map<string, any[]>();
for (const e of allEps) byTask.set(e.id, [...(byTask.get(e.id) ?? []), e]);
const tasks = [...byTask.entries()].map(([id, eps]) => {
  const tot = eps.map((e) => e.totalTokens), out = eps.map((e) => e.ledger.output), usdv = eps.map((e) => e.ledger.usd).filter((x) => x !== null) as number[];
  return {
    id, title: eps[0].title, difficulty: eps[0].difficulty, runs: eps.length, passRate: eps.filter((e) => e.passed).length / eps.length,
    totalTokens: { mean: mean(tot), median: median(tot), min: Math.min(...tot), max: Math.max(...tot) },
    input: { median: median(eps.map((e) => e.ledger.input)) }, cacheRead: { median: median(eps.map((e) => e.ledger.cacheRead)) },
    output: { mean: mean(out), median: median(out) }, reasoning: { median: median(eps.map((e) => e.ledger.reasoning)) },
    requests: { median: median(eps.map((e) => e.ledger.requests)) },
    preambleFirst: { median: median(eps.map((e) => e.ledger.est.preambleFirst)) },
    toolResults: { median: median(eps.map((e) => e.ledger.est.toolResultsTotal)) },
    toolArgs: { median: median(eps.map((e) => e.ledger.est.outToolArgs)) },
    usd: usdv.length === eps.length ? { mean: mean(usdv), median: median(usdv) } : null,
    wallMs: { median: median(eps.map((e) => e.wallMs)) },
  };
});
const agentVersion = sh(`bash "${adapter}" --version 2>/dev/null`, ROOT).stdout.trim() || null;
const summary = {
  agent: args.agent, agentVersion, model: args.model, upstream: args.upstream, baseTag: args.tag,
  baseCommit: sh(`git -C "${ROOT}" rev-parse "${args.tag}^{commit}"`, ROOT).stdout.trim(),
  updated: new Date().toISOString(), tasks, episodes: allEps,
};
writeFileSync(jsonPath, JSON.stringify(summary, null, 2));

const f = (n: number) => Math.round(n).toLocaleString("en-US");
const toolTotals: Record<string, { n: number; argTok: number }> = {};
for (const e of allEps) for (const [k, v] of Object.entries(e.ledger.toolCalls as Record<string, { n: number; argTok: number }>)) { const t = (toolTotals[k] ??= { n: 0, argTok: 0 }); t.n += v.n; t.argTok += v.argTok; }
const lines = [
  `# ${args.agent} / ${args.model}`, "",
  `agent ${agentVersion ?? "?"} · base \`${args.tag}\` (${summary.baseCommit.slice(0, 8)}) · updated ${summary.updated}`, "",
  "Medians over runs. Tokens are provider-reported; *est.* columns are o200k estimates from the traffic (PLAN §13.1 categories).", "",
  "| # | Task | Diff. | Runs | Pass | Total tok (median) | mean | Input | Cached | Output | Reasoning | Req | Preamble est. | Tool results est. | Tool args est. | $ | Time |",
  "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|",
  ...tasks.map((t) => `| ${t.id} | ${t.title} | ${t.difficulty} | ${t.runs} | ${Math.round(t.passRate * 100)}% | ${f(t.totalTokens.median)} | ${f(t.totalTokens.mean)} | ${f(t.input.median)} | ${f(t.cacheRead.median)} | ${f(t.output.median)} | ${f(t.reasoning.median)} | ${t.requests.median} | ${f(t.preambleFirst.median)} | ${f(t.toolResults.median)} | ${f(t.toolArgs.median)} | ${t.usd ? t.usd.median.toFixed(4) : "–"} | ${(t.wallMs.median / 1000).toFixed(0)}s |`),
  "", `**Pass rate ${Math.round(100 * mean(tasks.map((t) => t.passRate)))}% · Σ median total ${f(tasks.reduce((a, t) => a + t.totalTokens.median, 0))} tokens**`, "",
  "## Tool calls (all episodes)", "", "| Tool | Calls | Arg tokens est. | per call |", "|---|---|---|---|",
  ...Object.entries(toolTotals).sort((a, b) => b[1].n - a[1].n).map(([k, v]) => `| ${k} | ${v.n} | ${f(v.argTok)} | ${f(v.argTok / Math.max(1, v.n))} |`), "",
];
writeFileSync(join(outDir, `${slug}.md`), lines.join("\n"));
console.error(`\nresults: ${jsonPath}\n         ${join(outDir, `${slug}.md`)}\n         per-run logs: ${runDir}`);
