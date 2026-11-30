import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { startDispatcher, type NotificationPorts } from "./dispatcher";
import { Outbox, defaultOutboxOptions, type OutboxOptions } from "./outbox";
import { PreferenceStore } from "./preferences";
import { registerNotificationRoutes } from "./routes";
import { memoryTransports, type MemoryTransport } from "./transports";

export type { NotificationPorts } from "./dispatcher";
export type { OutboxMessage } from "./outbox";
export type { NotificationPreferences } from "./preferences";

export interface NotificationsModule {
  outbox: Outbox;
  preferences: PreferenceStore;
  /** The in-memory fake transports (inspect deliveries, inject failures). */
  transports: { email: MemoryTransport; sms: MemoryTransport };
  register(router: Router): void;
}

export function createNotificationsModule(p: Platform, ports: NotificationPorts = {}, opts: OutboxOptions = defaultOutboxOptions): NotificationsModule {
  const transports = memoryTransports();
  const outbox = new Outbox(transports, opts);
  const preferences = new PreferenceStore();
  startDispatcher(p, outbox, preferences, ports);
  return { outbox, preferences, transports, register: (router) => registerNotificationRoutes(router, p, outbox, preferences) };
}
