/**
 * Minimal mustache-like templates:
 * `{{path.to.value}}` (HTML-escaped), `{{{raw}}}`, `{{value|filter}}`,
 * `{{#each list}}…{{this.x}} {{@index}}…{{/each}}`, `{{#if flag}}…{{else}}…{{/if}}`.
 */
export type Filter = (value: unknown) => string;

type Node =
  | { kind: "text"; text: string }
  | { kind: "var"; path: string; filters: string[]; raw: boolean }
  | { kind: "each"; path: string; body: Node[] }
  | { kind: "if"; path: string; then: Node[]; else: Node[] };

const TAG = /\{\{(\{?)\s*([^}]*?)\s*\}?\}\}/g;

export function compile(source: string): Node[] {
  const root: Node[] = [];
  const stack: { node: Node | null; target: Node[] }[] = [{ node: null, target: root }];
  const top = () => stack[stack.length - 1];
  let last = 0;
  for (const m of source.matchAll(TAG)) {
    const at = m.index ?? 0;
    if (at > last) top().target.push({ kind: "text", text: source.slice(last, at) });
    last = at + m[0].length;
    const [, brace, expr] = m;
    if (expr.startsWith("#each ") || expr.startsWith("#if ")) {
      const [head, path = ""] = expr.slice(1).split(/\s+/, 2);
      const node: Node = head === "each" ? { kind: "each", path, body: [] } : { kind: "if", path, then: [], else: [] };
      top().target.push(node);
      stack.push({ node, target: node.kind === "each" ? node.body : (node as { then: Node[] }).then });
    } else if (expr === "else") {
      const frame = top();
      if (frame.node?.kind !== "if") throw new Error("{{else}} outside {{#if}}");
      frame.target = frame.node.else;
    } else if (expr === "/each" || expr === "/if") {
      const frame = stack.pop();
      if (!frame?.node || frame.node.kind !== expr.slice(1)) throw new Error(`unexpected {{${expr}}}`);
    } else {
      const [path, ...filters] = expr.split("|").map((s) => s.trim());
      top().target.push({ kind: "var", path, filters, raw: brace === "{" });
    }
  }
  if (stack.length !== 1) throw new Error("unclosed block in template");
  if (last < source.length) root.push({ kind: "text", text: source.slice(last) });
  return root;
}

export function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}

type Scope = { data: unknown; index?: number; parent?: Scope };

function lookup(scope: Scope, path: string): unknown {
  if (path === "@index") return scope.index;
  if (path === "this") return scope.data;
  const parts = path.replace(/^this\./, "").split(".");
  for (let s: Scope | undefined = scope; s; s = s.parent) {
    let v: unknown = s.data;
    for (const p of parts) v = v != null && typeof v === "object" ? (v as Record<string, unknown>)[p] : undefined;
    if (v !== undefined || path.startsWith("this.")) return v;
  }
  return undefined;
}

const truthy = (v: unknown) => (Array.isArray(v) ? v.length > 0 : !!v);

function renderNodes(nodes: Node[], scope: Scope, filters: Record<string, Filter>, escape: boolean): string {
  let out = "";
  for (const n of nodes) {
    if (n.kind === "text") out += n.text;
    else if (n.kind === "if") out += renderNodes(truthy(lookup(scope, n.path)) ? n.then : n.else, scope, filters, escape);
    else if (n.kind === "each") {
      const list = lookup(scope, n.path);
      if (Array.isArray(list)) list.forEach((item, index) => (out += renderNodes(n.body, { data: item, index, parent: scope }, filters, escape)));
    } else {
      let value = lookup(scope, n.path);
      for (const name of n.filters) {
        const f = filters[name];
        if (!f) throw new Error(`unknown template filter: ${name}`);
        value = f(value);
      }
      const text = value == null ? "" : String(value);
      out += escape && !n.raw ? escapeHtml(text) : text;
    }
  }
  return out;
}

export function render(source: string | Node[], data: unknown, filters: Record<string, Filter> = {}, opts: { escape?: boolean } = {}): string {
  const nodes = typeof source === "string" ? compile(source) : source;
  return renderNodes(nodes, { data }, filters, opts.escape ?? true);
}
