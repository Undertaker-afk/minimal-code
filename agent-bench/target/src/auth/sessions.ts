import { createHash } from "node:crypto";
import type { Clock } from "../util/clock";
import { IdSequence, randomToken } from "../util/ids";

export interface Session {
  id: string;
  userId: string;
  createdAt: number;
  expiresAt: number;
}

export interface SessionPolicy {
  /** Idle timeout; every authenticated request pushes the expiry out again. */
  ttlMs: number;
  /** Hard cap measured from login, regardless of activity. */
  maxAgeMs: number;
}

export const DEFAULT_SESSION_POLICY: SessionPolicy = { ttlMs: 7 * 86_400_000, maxAgeMs: 30 * 86_400_000 };

const digest = (token: string) => createHash("sha256").update(token).digest("hex");

/**
 * Opaque bearer-token sessions. Only a SHA-256 digest of each token is kept, so a dump of the
 * store does not leak usable credentials.
 */
export class SessionStore {
  private byDigest = new Map<string, Session>();
  private digestById = new Map<string, string>();
  private ids = new IdSequence("ses");

  constructor(private readonly clock: Clock, private readonly policy: SessionPolicy = DEFAULT_SESSION_POLICY) {}

  create(userId: string): { token: string; session: Session } {
    const token = randomToken(32);
    const now = this.clock.now().getTime();
    const session: Session = { id: this.ids.take(), userId, createdAt: now, expiresAt: now + this.policy.ttlMs };
    const d = digest(token);
    this.byDigest.set(d, session);
    this.digestById.set(session.id, d);
    return { token, session: { ...session } };
  }

  /** Returns the live session for a token and slides its expiry; expired sessions are dropped. */
  touch(token: string): Session | undefined {
    const d = digest(token);
    const session = this.byDigest.get(d);
    if (!session) return undefined;
    const now = this.clock.now().getTime();
    if (now >= session.expiresAt) {
      this.revoke(session.id);
      return undefined;
    }
    session.expiresAt = Math.min(now + this.policy.ttlMs, session.createdAt + this.policy.maxAgeMs);
    return { ...session };
  }

  revoke(sessionId: string): void {
    const d = this.digestById.get(sessionId);
    if (!d) return;
    this.byDigest.delete(d);
    this.digestById.delete(sessionId);
  }

  revokeAllForUser(userId: string): number {
    let n = 0;
    for (const s of [...this.byDigest.values()]) {
      if (s.userId === userId) {
        this.revoke(s.id);
        n++;
      }
    }
    return n;
  }

  get size(): number {
    return this.byDigest.size;
  }
}
