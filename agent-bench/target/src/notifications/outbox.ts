import { IdSequence } from "../util/ids";
import { backoffDelay, type BackoffPolicy } from "../util/retry";
import type { TemplateName } from "./templates";
import type { Channel, Transports } from "./transports";

export type MessageStatus = "queued" | "sent" | "failed" | "dead";

export interface OutboxMessage {
  id: string;
  channel: Channel;
  to: string;
  subject: string;
  body: string;
  template: TemplateName;
  status: MessageStatus;
  attempts: number;
  nextAttemptAt?: string;
  lastError?: string;
  createdAt: string;
  sentAt?: string;
}

export interface OutboxOptions {
  maxAttempts: number;
  backoff: BackoffPolicy;
}

export const defaultOutboxOptions: OutboxOptions = { maxAttempts: 5, backoff: { baseMs: 30_000, factor: 2, maxMs: 30 * 60_000, jitter: 0 } };

/**
 * Durable-in-memory outbox. Messages are queued, then delivered by `process(now)`; failures are
 * retried with exponential backoff (status `failed` until due again), and after `maxAttempts` go `dead`.
 */
export class Outbox {
  private messages: OutboxMessage[] = [];
  private ids = new IdSequence("msg");

  constructor(
    private readonly transports: Transports,
    private readonly opts: OutboxOptions = defaultOutboxOptions,
  ) {}

  enqueue(msg: Pick<OutboxMessage, "channel" | "to" | "subject" | "body" | "template">, now: Date): OutboxMessage {
    const m: OutboxMessage = { ...msg, id: this.ids.take(), status: "queued", attempts: 0, createdAt: now.toISOString() };
    this.messages.push(m);
    return m;
  }

  list(status?: MessageStatus): OutboxMessage[] {
    return this.messages.filter((m) => !status || m.status === status).map((m) => ({ ...m }));
  }

  /** Attempts every message that is due; returns how many changed to each outcome. */
  async process(now: Date): Promise<{ sent: number; failed: number; dead: number }> {
    const result = { sent: 0, failed: 0, dead: 0 };
    const due = this.messages.filter(
      (m) => m.status === "queued" || (m.status === "failed" && (!m.nextAttemptAt || Date.parse(m.nextAttemptAt) <= now.getTime())),
    );
    for (const m of due) {
      m.attempts++;
      try {
        await this.transports[m.channel].send(m);
        Object.assign(m, { status: "sent", sentAt: now.toISOString(), nextAttemptAt: undefined, lastError: undefined });
        result.sent++;
      } catch (e) {
        m.lastError = e instanceof Error ? e.message : String(e);
        if (m.attempts >= this.opts.maxAttempts) {
          Object.assign(m, { status: "dead", nextAttemptAt: undefined });
          result.dead++;
        } else {
          m.status = "failed";
          m.nextAttemptAt = new Date(now.getTime() + backoffDelay(m.attempts, this.opts.backoff)).toISOString();
          result.failed++;
        }
      }
    }
    return result;
  }

  /** Removes every message addressed to one of the recipients (GDPR erasure). */
  purge(recipients: string[]): number {
    const drop = new Set(recipients.map((r) => r.toLowerCase()));
    const before = this.messages.length;
    this.messages = this.messages.filter((m) => !drop.has(m.to.toLowerCase()));
    return before - this.messages.length;
  }
}
