/**
 * Result type and the error type used by the extension modules (customers, payments, ...).
 * The core shop modules throw plain `Error`s; extension code throws `DomainError` so the
 * HTTP layer can map it to a status code.
 */
export type Result<T, E = DomainError> = { ok: true; value: T } | { ok: false; error: E };

export const ok = <T>(value: T): Result<T, never> => ({ ok: true, value });
export const err = <E>(error: E): Result<never, E> => ({ ok: false, error });

export type DomainErrorCode =
  | "invalid"
  | "not_found"
  | "conflict"
  | "unauthorized"
  | "forbidden"
  | "rate_limited"
  | "too_large"
  | "unprocessable";

const STATUS: Record<DomainErrorCode, number> = {
  invalid: 400,
  unauthorized: 401,
  forbidden: 403,
  not_found: 404,
  conflict: 409,
  too_large: 413,
  unprocessable: 422,
  rate_limited: 429,
};

export interface FieldIssue {
  path: string;
  message: string;
}

export class DomainError extends Error {
  readonly status: number;

  constructor(
    readonly kind: DomainErrorCode,
    message: string,
    readonly issues: FieldIssue[] = [],
  ) {
    super(message);
    this.name = "DomainError";
    this.status = STATUS[kind];
  }

  static invalid(message: string, issues: FieldIssue[] = []): DomainError {
    return new DomainError("invalid", message, issues);
  }

  static notFound(what: string, id: string): DomainError {
    return new DomainError("not_found", `${what} not found: ${id}`);
  }

  static conflict(message: string): DomainError {
    return new DomainError("conflict", message);
  }
}

/** Unwraps a result or throws its error. */
export function unwrap<T, E>(r: Result<T, E>): T {
  if (r.ok) return r.value;
  throw r.error;
}

/** Runs `fn` and captures a thrown DomainError as a failed result. Other errors propagate. */
export function attempt<T>(fn: () => T): Result<T> {
  try {
    return ok(fn());
  } catch (e) {
    if (e instanceof DomainError) return err(e);
    throw e;
  }
}

export function mapResult<T, U, E>(r: Result<T, E>, fn: (value: T) => U): Result<U, E> {
  return r.ok ? ok(fn(r.value)) : r;
}
