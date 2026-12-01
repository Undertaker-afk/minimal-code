import type { ApiClient } from "../core/api";

export interface PublicSettings {
  shopName: string;
  supportEmail: string;
  freeShippingThreshold?: number;
}

const DEFAULT_SETTINGS: PublicSettings = { shopName: "shopkeep", supportEmail: "" };

/** Feature flags and public settings, loaded once at boot. Missing endpoints mean "all off". */
export class Flags {
  private flags: Record<string, boolean> = {};
  settings: PublicSettings = DEFAULT_SETTINGS;

  async load(api: ApiClient): Promise<void> {
    const [flags, settings] = await Promise.all([
      api.get<{ flags: Record<string, boolean> }>("/api/flags").catch(() => ({ flags: {} })),
      api.get<PublicSettings>("/api/settings/public").catch(() => DEFAULT_SETTINGS),
    ]);
    this.flags = flags.flags ?? {};
    this.settings = { ...DEFAULT_SETTINGS, ...settings };
  }

  enabled(key: string): boolean {
    return this.flags[key] === true;
  }
}
