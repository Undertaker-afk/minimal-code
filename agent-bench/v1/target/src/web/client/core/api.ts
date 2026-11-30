/** HTTP client with a single, normalized error type. */

export class ApiError extends Error {
  constructor(readonly status: number, message: string, readonly code?: string) {
    super(message);
    this.name = "ApiError";
  }
}

const FALLBACK_MESSAGES: Record<number, string> = {
  0: "Network error. Check your connection and try again.",
  401: "Please sign in to continue.",
  403: "You do not have access to this.",
  404: "Not found.",
  429: "Too many attempts. Please wait a moment.",
};

/** Accepts `{error: string}`, `{error: {code, message}}`, `{error: string, code}`, `{message}` or anything else. */
export function normalizeError(status: number, body: unknown): ApiError {
  const fallback = FALLBACK_MESSAGES[status] ?? (status >= 500 ? "Something went wrong on our side." : `Request failed (${status}).`);
  if (!body || typeof body !== "object") return new ApiError(status, fallback);
  const b = body as Record<string, unknown>;
  const code = typeof b.code === "string" ? b.code : undefined;
  if (typeof b.error === "string" && b.error) return new ApiError(status, b.error, code);
  if (b.error && typeof b.error === "object") {
    const e = b.error as Record<string, unknown>;
    const message = typeof e.message === "string" && e.message ? e.message : fallback;
    return new ApiError(status, message, typeof e.code === "string" ? e.code : code);
  }
  if (typeof b.message === "string" && b.message) return new ApiError(status, b.message, code);
  return new ApiError(status, fallback, code);
}

export async function errorFromResponse(res: Response): Promise<ApiError> {
  const text = await res.text().catch(() => "");
  let body: unknown;
  try {
    body = text ? JSON.parse(text) : undefined;
  } catch {
    body = undefined;
  }
  return normalizeError(res.status, body);
}

export interface ApiOptions {
  fetch?: typeof fetch;
  baseUrl?: string;
  token?: () => string | undefined;
}

export interface ApiClient {
  get<T>(path: string, signal?: AbortSignal): Promise<T>;
  post<T>(path: string, body?: unknown): Promise<T>;
  put<T>(path: string, body?: unknown): Promise<T>;
  patch<T>(path: string, body?: unknown): Promise<T>;
  del(path: string): Promise<void>;
  blob(path: string): Promise<Blob>;
}

export function createApi(opts: ApiOptions = {}): ApiClient {
  const doFetch = opts.fetch ?? ((input, init) => fetch(input, init));
  const base = opts.baseUrl ?? "";

  async function send(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<Response> {
    const headers: Record<string, string> = { accept: "application/json" };
    const token = opts.token?.();
    if (token) headers.authorization = `Bearer ${token}`;
    if (body !== undefined) headers["content-type"] = "application/json";
    let res: Response;
    try {
      res = await doFetch(base + path, { method, headers, signal, body: body === undefined ? undefined : JSON.stringify(body) });
    } catch (err) {
      if ((err as Error).name === "AbortError") throw err;
      throw normalizeError(0, undefined);
    }
    if (!res.ok) throw await errorFromResponse(res);
    return res;
  }

  async function json<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
    const res = await send(method, path, body, signal);
    if (res.status === 204) return undefined as T;
    const text = await res.text();
    return (text ? JSON.parse(text) : undefined) as T;
  }

  return {
    get: (path, signal) => json("GET", path, undefined, signal),
    post: (path, body) => json("POST", path, body ?? {}),
    put: (path, body) => json("PUT", path, body ?? {}),
    patch: (path, body) => json("PATCH", path, body ?? {}),
    del: async (path) => void (await send("DELETE", path)),
    blob: async (path) => (await send("GET", path)).blob(),
  };
}

export const isApiError = (err: unknown, status?: number): err is ApiError =>
  err instanceof ApiError && (status === undefined || err.status === status);
