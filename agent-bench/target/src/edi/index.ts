import type { Router } from "../http/router";
import type { EdiService } from "./service";
import { createEdiService } from "./service";
import { registerEdiRoutes } from "./routes";

export type { IEdiSegment, EdiDocument, EdiDocumentType, PoDocument, InvoiceDocument, AsnDocument, EdiValidationIssue, EdiValidationResult, PositionalSpec } from "./types";
export type { EdiService } from "./service";
export { defaultPositionalSpec } from "./service";

export interface EdiModule {
  name: string;
  service: EdiService;
  register(router: Router): void;
}

export function createEdiModule(): EdiModule {
  const service = createEdiService();
  return {
    name: "edi",
    service,
    register(router) {
      registerEdiRoutes(router, service);
    },
  };
}
