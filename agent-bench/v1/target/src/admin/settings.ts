import type { Platform } from "../platform/platform";
import { DomainError, type FieldIssue } from "../util/result";
import { email, int, string, type Schema } from "../util/schema";

interface SettingDef<T> {
  schema: Schema<T>;
  default: T;
}

const def = <T>(schema: Schema<T>, fallback: T): SettingDef<T> => ({ schema, default: fallback });

export const SETTINGS = {
  "shop.name": def(string({ min: 1, max: 80 }), "shopkeep"),
  "shop.supportEmail": def(email(), "support@shopkeep.example"),
  /** Goods total in cents from which shipping is free. */
  "checkout.freeShippingThreshold": def(int({ min: 0, max: 1_000_000 }), 5000),
  "orders.lowStockThreshold": def(int({ min: 0, max: 10_000 }), 5),
};

export type SettingKey = keyof typeof SETTINGS;
export type SettingValues = { [K in SettingKey]: (typeof SETTINGS)[K]["default"] };

const isKey = (k: string): k is SettingKey => Object.hasOwn(SETTINGS, k);

/** Typed key/value settings; every write is validated against the key's schema. */
export class SettingsStore {
  private values = new Map<SettingKey, unknown>();

  constructor(private readonly p: Platform) {}

  get<K extends SettingKey>(key: K): SettingValues[K] {
    return (this.values.has(key) ? this.values.get(key) : SETTINGS[key].default) as SettingValues[K];
  }

  all(): SettingValues {
    return Object.fromEntries((Object.keys(SETTINGS) as SettingKey[]).map((k) => [k, this.get(k)])) as SettingValues;
  }

  /** Validates every entry first, then applies all of them (all or nothing). */
  update(patch: Record<string, unknown>, actor: string): SettingValues {
    const issues: FieldIssue[] = [];
    const parsed: [SettingKey, unknown][] = [];
    for (const [key, raw] of Object.entries(patch)) {
      if (!isKey(key)) {
        issues.push({ path: key, message: "unknown setting" });
        continue;
      }
      const r = (SETTINGS[key].schema as Schema<unknown>).parse(raw, key);
      if (r.ok) parsed.push([key, r.value]);
      else issues.push(...r.error);
    }
    if (issues.length) throw DomainError.invalid(`invalid settings: ${issues.map((i) => `${i.path} ${i.message}`).join("; ")}`, issues);
    const at = this.p.clock.now().toISOString();
    for (const [key, value] of parsed) {
      this.values.set(key, value);
      this.p.bus.emit("settings.changed", { key, actor, at });
    }
    return this.all();
  }

  publicView(): { shopName: string; supportEmail: string; freeShippingThreshold: number } {
    return {
      shopName: this.get("shop.name"),
      supportEmail: this.get("shop.supportEmail"),
      freeShippingThreshold: this.get("checkout.freeShippingThreshold"),
    };
  }
}
