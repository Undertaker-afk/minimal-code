import { describe, expect, test, beforeEach, afterEach } from "bun:test";
import { createDeps } from "../../src/server";
import { mkdtemp, mkdir, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createPlatform } from "../../src/platform/platform";
import { Router } from "../../src/http/router";
import { createFiledropsModule } from "../../src/filedrops";

let dir: string;

beforeEach(async () => {
  dir = await mkdtemp(join(tmpdir(), "filedrops-"));
});

afterEach(async () => {
  await rm(dir, { recursive: true, force: true });
});

describe("filedrops service", () => {
  test("scan and process csv files in drop folder", async () => {
    await writeFile(join(dir, "orders.csv"), "id,amount\n1,100\n2,200\n");
    await writeFile(join(dir, "notes.txt"), "ignore me\n");

    const mod = createFiledropsModule();
    mod.service.registerSpec("drop-1", {
      source: "sftp",
      name: "orders-drop",
      localPath: dir,
      filePattern: "*.csv",
    });

    const run = await mod.service.executeDrop("drop-1");
    expect(run.status).toBe("completed");
    expect(run.filesFound).toBe(1);
    expect(run.filesProcessed).toBe(1);
    expect(run.filesFailed).toBe(0);
  });

  test("reports failed file when too large", async () => {
    await writeFile(join(dir, "big.csv"), "a,b\n1,2\n3,4\n5,6\n");
    const mod = createFiledropsModule();
    mod.service.registerSpec("drop-1", {
      source: "sftp",
      name: "big-drop",
      localPath: dir,
      filePattern: "*.csv",
      maxFileSize: 10,
    });
    const run = await mod.service.executeDrop("drop-1");
    expect(run.filesFound).toBe(1);
    expect(run.filesFailed).toBe(1);
    expect(run.issues.some((i) => i.code === "file_too_large")).toBe(true);
  });

  test("records runs and stats", async () => {
    await writeFile(join(dir, "a.csv"), "x\n1\n");
    const mod = createFiledropsModule();
    mod.service.registerSpec("drop-1", { source: "sftp", name: "d", localPath: dir, filePattern: "*.csv" });
    await mod.service.executeDrop("drop-1");
    await mod.service.executeDrop("drop-1");
    const stats = mod.service.getStats();
    expect(stats.totalRuns).toBe(2);
    expect(stats.activeDrops).toBe(1);
    expect(mod.service.listRuns("drop-1")).toHaveLength(2);
  });
});

describe("filedrops routes", () => {
  test("register, list, and run via http", async () => {
    await writeFile(join(dir, "data.csv"), "id\n1\n");
    const mod = createFiledropsModule();
    const router = new Router();
    mod.register(router);
    const p = createPlatform(createDeps());

    const mkReq = (method: string, path: string, body?: unknown) => {
      const req = new Request(`http://test${path}`, {
        method,
        headers: body ? { "content-type": "application/json" } : {},
        body: body ? JSON.stringify(body) : undefined,
      });
      return { req, url: new URL(req.url), query: new URL(req.url).searchParams, deps: p.deps, requestId: "t" };
    };

    const reg = await router.handle(mkReq("POST", "/api/filedrops", {
      id: "drop-1",
      source: "sftp",
      name: "orders",
      localPath: dir,
      filePattern: "*.csv",
    }));
    expect(reg?.status).toBe(201);

    const list = await router.handle(mkReq("GET", "/api/filedrops"));
    expect(list?.status).toBe(200);
    const listBody = await list!.json() as any;
    expect(listBody.drops.length).toBe(1);

    const runRes = await router.handle(mkReq("POST", "/api/filedrops/drop-1/run"));
    expect(runRes?.status).toBe(200);
    const runBody = await runRes!.json() as any;
    expect(runBody.status).toBe("completed");
    expect(runBody.filesProcessed).toBe(1);

    const statsRes = await router.handle(mkReq("GET", "/api/filedrops/stats"));
    expect(statsRes?.status).toBe(200);
  });
});
