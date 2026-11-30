import type { DropSpec, DropRun, DropCursor, DropStats, FileResult } from "./types";
import { runDrop } from "./watcher";

export interface FiledropsState {
  specs: Map<string, DropSpec>;
  runs: Map<string, DropRun>;
  cursors: Map<string, DropCursor>;
  nextId: number;
}

export class FiledropsService implements FiledropsState {
  specs = new Map<string, DropSpec>();
  runs = new Map<string, DropRun>();
  cursors = new Map<string, DropCursor>();
  nextId = 1;

  registerSpec(id: string, spec: DropSpec): void {
    this.specs.set(id, spec);
  }

  getSpec(id: string): DropSpec | undefined {
    return this.specs.get(id);
  }

  listSpecs(): DropSpec[] {
    return Array.from(this.specs.values());
  }

  async executeDrop(dropId: string): Promise<DropRun> {
    const spec = this.specs.get(dropId);
    if (!spec) throw new Error(`drop spec not found: ${dropId}`);
    const run = await runDrop(spec, dropId);
    this.runs.set(run.id, run);
    this.cursors.set(dropId, {
      dropId,
      lastFile: run.filesFound > 0 ? "last" : "",
      lastProcessedAt: run.endedAt ?? run.startedAt,
      recordCount: run.filesProcessed,
    });
    return run;
  }

  getRun(id: string): DropRun | undefined {
    return this.runs.get(id);
  }

  listRuns(dropId?: string): DropRun[] {
    const all = Array.from(this.runs.values());
    return dropId ? all.filter(r => r.dropId === dropId) : all;
  }

  getStats(): DropStats {
    const runs = Array.from(this.runs.values());
    return {
      totalRuns: runs.length,
      totalFilesFound: runs.reduce((s, r) => s + r.filesFound, 0),
      totalFilesProcessed: runs.reduce((s, r) => s + r.filesProcessed, 0),
      totalBytesProcessed: runs.reduce((s, r) => s + r.bytesProcessed, 0),
      activeDrops: this.specs.size,
    };
  }
}
