import type { ContextFactory } from "../contexts";
import { createIntegrationsModule } from "../../integrations";
import { createEdiModule } from "../../edi";
import { createFiledropsModule } from "../../filedrops";

const integrations = createIntegrationsModule();
const edi = createEdiModule();
const filedrops = createFiledropsModule();

/** Bounded contexts registered by this package group. */
export const contexts: ContextFactory[] = [
  (_platform, _core) => integrations,
  (_platform, _core) => edi,
  (_platform, _core) => filedrops,
];
