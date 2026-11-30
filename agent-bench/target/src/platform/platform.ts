import type { AppDeps } from "../server";
import { systemClock, type Clock } from "../util/clock";
import { EventBus } from "../util/event-bus";
import type { ShopEvents } from "./events";

export interface PlatformConfig {
  /** Country the shop ships from and charges VAT in by default. */
  homeCountry: string;
  currency: "EUR";
  /** Shared secret for payment provider webhooks. */
  webhookSecret: string;
}

/** Shared infrastructure handed to every extension module. */
export interface Platform {
  deps: AppDeps;
  clock: Clock;
  bus: EventBus<ShopEvents>;
  config: PlatformConfig;
}

export const defaultConfig: PlatformConfig = { homeCountry: "DE", currency: "EUR", webhookSecret: "whsec_dev_only" };

export function createPlatform(deps: AppDeps, overrides: Partial<Omit<Platform, "deps">> = {}): Platform {
  return {
    deps,
    clock: overrides.clock ?? systemClock,
    bus: overrides.bus ?? new EventBus<ShopEvents>(),
    config: { ...defaultConfig, ...overrides.config },
  };
}

/** ISO timestamp from the platform clock. */
export const nowIso = (p: Pick<Platform, "clock">): string => p.clock.now().toISOString();
