/** Pure path matching. Patterns are `/`-separated; `:name` captures one segment. */

export type Params = Record<string, string>;

export interface RouteMatch<T> {
  route: T;
  params: Params;
}

function segments(path: string): string[] {
  return path.split("/").filter(Boolean);
}

export function matchPattern(pattern: string, pathname: string): Params | null {
  const want = segments(pattern);
  const got = segments(pathname);
  if (want.length !== got.length) return null;
  const params: Params = {};
  for (let i = 0; i < want.length; i++) {
    const w = want[i];
    if (w.startsWith(":")) {
      let value: string;
      try {
        value = decodeURIComponent(got[i]);
      } catch {
        return null;
      }
      params[w.slice(1)] = value;
    } else if (w !== got[i]) {
      return null;
    }
  }
  return params;
}

/** First route (in declaration order) whose pattern matches wins. */
export function matchRoute<T extends { pattern: string }>(routes: readonly T[], pathname: string): RouteMatch<T> | null {
  for (const route of routes) {
    const params = matchPattern(route.pattern, pathname);
    if (params) return { route, params };
  }
  return null;
}

/** Fill a pattern with params, encoding each segment. */
export function buildPath(pattern: string, params: Params = {}): string {
  const path = segments(pattern)
    .map((s) => {
      if (!s.startsWith(":")) return s;
      const value = params[s.slice(1)];
      if (value === undefined) throw new Error(`missing route param ${s} for ${pattern}`);
      return encodeURIComponent(value);
    })
    .join("/");
  return `/${path}`;
}
