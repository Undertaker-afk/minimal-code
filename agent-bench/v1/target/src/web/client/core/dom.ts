/**
 * Element builder. Text is always inserted as text nodes; there is deliberately no way to set
 * innerHTML, so untrusted data can never become markup.
 */

export type Child = Node | string | number | false | null | undefined | Child[];
type Listener = (event: any) => void;
export type Attrs = Record<string, string | number | boolean | null | undefined | Listener>;

const PROPS = new Set(["value", "checked", "selected", "disabled", "indeterminate"]);

function applyAttrs(el: Element, attrs: Attrs): void {
  for (const [key, value] of Object.entries(attrs)) {
    if (value === undefined || value === null || value === false) continue;
    if (typeof value === "function") {
      el.addEventListener(key.slice(2).toLowerCase(), value);
    } else if (key === "class") {
      el.setAttribute("class", String(value));
    } else if (PROPS.has(key) && key in el) {
      (el as any)[key] = value;
    } else {
      el.setAttribute(key, value === true ? "" : String(value));
    }
  }
}

function append(parent: Node, children: Child[]): void {
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    if (Array.isArray(child)) append(parent, child);
    else if (child instanceof Node) parent.appendChild(child);
    else parent.appendChild(document.createTextNode(String(child)));
  }
}

export function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs?: Attrs | null, ...children: Child[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (attrs) applyAttrs(el, attrs);
  append(el, children);
  return el;
}

const SVG_NS = "http://www.w3.org/2000/svg";

export function svg(tag: string, attrs?: Attrs | null, ...children: Child[]): SVGElement {
  const el = document.createElementNS(SVG_NS, tag) as SVGElement;
  if (attrs) applyAttrs(el, attrs);
  append(el, children);
  return el;
}

export function fragment(...children: Child[]): DocumentFragment {
  const frag = document.createDocumentFragment();
  append(frag, children);
  return frag;
}

/** Replace all children of `el`. */
export function mount(el: Element, ...children: Child[]): void {
  el.replaceChildren();
  append(el, children);
}

/** Reads a form's named fields as trimmed strings. */
export function formValues(form: HTMLFormElement): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of new FormData(form)) if (typeof v === "string") out[k] = v.trim();
  return out;
}

let idCounter = 0;
export function uid(prefix = "f"): string {
  return `${prefix}-${++idCounter}`;
}

/** Disables a form's controls while `task` runs. */
export async function busy<T>(form: HTMLFormElement, task: () => Promise<T>): Promise<T> {
  const fieldset = [...form.elements] as HTMLButtonElement[];
  const prev = fieldset.map((c) => c.disabled);
  fieldset.forEach((c) => (c.disabled = true));
  form.setAttribute("aria-busy", "true");
  try {
    return await task();
  } finally {
    fieldset.forEach((c, i) => (c.disabled = prev[i]));
    form.removeAttribute("aria-busy");
  }
}
