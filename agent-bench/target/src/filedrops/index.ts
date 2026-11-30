import type { Router } from "../http/router";
import type { Platform } from "../platform/platform";
import type { FiledropsService } from "./service";
import { FiledropsService as FiledropsServiceImpl } from "./service";
import { registerFiledropsRoutes } from "./routes";

export type { DropSource, DropSpec, DropRun, DropCursor, DropStats, FileResult, ProcessingDefer } from "./types";
export type { ImportIssue } from "../integrations/types";

export interface FiledropsModule {
  name: string;
  service: FiledropsService;
  register(router: Router): void;
}

export function createFiledropsModule(): FiledropsModule {
  const service = new FiledropsServiceImpl();
  return {
    name: "filedrops",
    service,
    register(router) {
      registerFiledropsRoutes(router, service);
    },
  };
}
