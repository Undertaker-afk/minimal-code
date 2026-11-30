export type Channel = "email" | "sms";

export interface OutgoingMessage {
  id: string;
  channel: Channel;
  to: string;
  subject: string;
  body: string;
}

export interface Transport {
  send(msg: OutgoingMessage): Promise<void>;
}

/** In-memory fake: records deliveries; failures can be injected for tests and demos. */
export class MemoryTransport implements Transport {
  readonly delivered: OutgoingMessage[] = [];
  private failures = 0;
  private failWhen?: (msg: OutgoingMessage) => boolean;

  constructor(readonly channel: Channel) {}

  /** The next `n` sends fail. */
  failNext(n = 1): void {
    this.failures += n;
  }

  /** Every matching send fails until cleared with `undefined`. */
  failFor(predicate: ((msg: OutgoingMessage) => boolean) | undefined): void {
    this.failWhen = predicate;
  }

  async send(msg: OutgoingMessage): Promise<void> {
    if (this.failures > 0) {
      this.failures--;
      throw new Error(`${this.channel} transport unavailable`);
    }
    if (this.failWhen?.(msg)) throw new Error(`${this.channel} delivery rejected for ${msg.to}`);
    this.delivered.push({ ...msg });
  }
}

export type Transports = Record<Channel, Transport>;

export const memoryTransports = (): { email: MemoryTransport; sms: MemoryTransport } => ({
  email: new MemoryTransport("email"),
  sms: new MemoryTransport("sms"),
});
