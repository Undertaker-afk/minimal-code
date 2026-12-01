import type { DropSpec, DropRun, FileResult } from "./types";
import { readCsvRecords } from "../import/csv-reader";
import type { ImportIssue } from "../integrations/types";

/** Determine if a filename matches the drop's pattern */
export function matchesPattern(filename: string, pattern: string | undefined): boolean {
  if (!pattern) return true;
  const escaped = pattern.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*").replace(/\?/g, ".");
  return new RegExp(`^${escaped}$`, "i").test(filename);
}

/** Scan a directory for files matching the spec. Returns sorted absolute paths. */
export async function scanDropFiles(localPath: string, pattern: string | undefined): Promise<string[]> {
  const { readdir } = await import("node:fs/promises");
  const { join } = await import("node:path");
  let entries: string[];
  try {
    entries = await readdir(localPath);
  } catch {
    return [];
  }
  return entries
    .filter((f) => matchesPattern(f, pattern))
    .sort()
    .map((f) => join(localPath, f));
}

/** Read a file and parse its records. */
export async function processFile(filePath: string, spec: DropSpec): Promise<FileResult> {
  const { basename } = await import("node:path");
  const fs = await import("node:fs/promises");
  const filename = basename(filePath);
  const issues: ImportIssue[] = [];
  let recordCount = 0;
  let status: FileResult["status"] = "processed";

  try {
    const stat = await fs.stat(filePath);
    if (spec.maxFileSize && spec.maxFileSize > 0 && stat.size > spec.maxFileSize) {
      issues.push({
        severity: "error",
        code: "file_too_large",
        message: `File ${filename} exceeds max size ${spec.maxFileSize}`,
      });
      return { filename, localPath: filePath, recordCount: 0, status: "failed", issues, processedAt: new Date().toISOString() };
    }

    const content = await fs.readFile(filePath, "utf8");
    const ext = filename.split(".").pop()?.toLowerCase();
    if (ext === "csv" || ext === "tsv") {
      const records = readCsvRecords(content);
      recordCount = records.length;
    } else if (ext === "edi" || ext === "x12") {
      recordCount = content.split("~").filter((s: string) => s.trim().length > 0).length;
    } else {
      recordCount = content.split(/\r?\n/).filter((l: string) => l.trim().length > 0).length;
    }
  } catch (e) {
    issues.push({
      severity: "error",
      code: "read_error",
      message: e instanceof Error ? e.message : String(e),
    });
    status = "failed";
  }

  return { filename, localPath: filePath, recordCount, status, issues, processedAt: new Date().toISOString() };
}

/** Run a single drop: scan, process, return results. */
export async function runDrop(spec: DropSpec, dropId: string): Promise<DropRun> {
  const run: DropRun = {
    id: `run_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`,
    dropId,
    startedAt: new Date().toISOString(),
    status: "running",
    filesFound: 0,
    filesProcessed: 0,
    filesSkipped: 0,
    filesFailed: 0,
    bytesProcessed: 0,
    issues: [],
  };

  const files = await scanDropFiles(spec.localPath, spec.filePattern);
  run.filesFound = files.length;

  for (const filePath of files) {
    const result = await processFile(filePath, spec);
    if (result.status === "processed") {
      run.filesProcessed++;
      run.bytesProcessed += result.recordCount;
    } else if (result.status === "skipped" || result.status === "dupe") {
      run.filesSkipped++;
    } else {
      run.filesFailed++;
    }
    run.issues.push(...result.issues);
  }

  run.status = run.filesFailed > 0 && run.filesProcessed === 0 ? "failed" : "completed";
  run.endedAt = new Date().toISOString();
  return run;
}
