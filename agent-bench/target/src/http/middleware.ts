import type { Middleware } from "./context";

/** Echoes the request id so clients can correlate logs. */
export const requestIdHeader: Middleware = async (ctx, next) => {
  const res = await next();
  res.headers.set("x-request-id", ctx.requestId);
  return res;
};

export interface LogLine {
  requestId: string;
  method: string;
  path: string;
  status: number;
  ms: number;
}

/** Access log; the sink defaults to nothing so tests stay quiet. */
export function accessLog(sink: (line: LogLine) => void, now: () => number = performance.now.bind(performance)): Middleware {
  return async (ctx, next) => {
    const t0 = now();
    const res = await next();
    sink({ requestId: ctx.requestId, method: ctx.req.method, path: ctx.url.pathname, status: res.status, ms: Math.round(now() - t0) });
    return res;
  };
}

/** API responses carry user data and must not be cached by browsers or proxies. */
export const noStore: Middleware = async (_ctx, next) => {
  const res = await next();
  if (!res.headers.has("cache-control")) res.headers.set("cache-control", "no-store");
  return res;
};
