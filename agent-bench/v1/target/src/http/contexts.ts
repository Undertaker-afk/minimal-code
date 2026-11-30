import type { Platform } from "../platform/platform";
import type { Router } from "./router";
import type { Services } from "./services";
import { contexts as valuePrograms } from "./contexts/value-programs";
import { contexts as delivery } from "./contexts/delivery";
import { contexts as retail } from "./contexts/retail";
import { contexts as integrations } from "./contexts/integrations";

/** A bounded context mounted under `/api/<name>/...`. */
export interface BoundedContext {
  name: string;
  register(router: Router): void;
}

/** Contexts get the platform (clock, ids, event bus, config) and read-only access to the core services. */
export type ContextFactory = (platform: Platform, core: Services) => BoundedContext;

export const CONTEXT_FACTORIES: readonly ContextFactory[] = [...valuePrograms, ...delivery, ...retail, ...integrations];
