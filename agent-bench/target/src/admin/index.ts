import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import { AuditLog } from "./audit-log";
import { FlagService } from "./flags";
import { registerAdminRoutes } from "./routes";
import { SettingsStore } from "./settings";

export type { AuditEntry, AuditQuery } from "./audit-log";
export type { FeatureFlag, FlagSubject } from "./flags";
export type { SettingKey, SettingValues } from "./settings";
export { AuditLog, FlagService, SettingsStore };

export interface AdminModule {
  audit: AuditLog;
  flags: FlagService;
  settings: SettingsStore;
  register(router: Router): void;
}

export function createAdminModule(p: Platform): AdminModule {
  const services = { audit: new AuditLog(p), flags: new FlagService(p), settings: new SettingsStore(p) };
  return { ...services, register: (router) => registerAdminRoutes(router, services) };
}
