import type { Cents } from "../money";
import type { ImportIssue } from "../integrations/types";

export type DropSource = "sftp" | "ftp" | "s3" | "http-url" | "email";

export interface DropSpec {
  source: DropSource;
  name: string;
  description?: string;
  remotePathTemplate?: string;
  localPath: string;
  filePattern?: string;
  maxFileSize?: number;
  autoDelete?: boolean;
  dedupe?: boolean;
  bucket?: string;
  authHeader?: string;
  imap?: { host: string; port: number; username: string; password: string; useTls: boolean; mailbox: string };
  pop3?: { host: string; port: number; username: string; password: string; useTls: boolean };
}

export interface DropRun {
  id: string;
  dropId: string;
  startedAt: string;
  endedAt?: string;
  status: "pending" | "running" | "completed" | "failed";
  filesFound: number;
  filesProcessed: number;
  filesSkipped: number;
  filesFailed: number;
  bytesProcessed: number;
  issues: ImportIssue[];
}

export interface DropCursor {
  dropId: string;
  lastFile: string;
  lastProcessedAt: string;
  recordCount: number;
}

export interface DropStats {
  totalRuns: number;
  totalFilesFound: number;
  totalFilesProcessed: number;
  totalBytesProcessed: number;
  activeDrops: number;
}

export interface FileResult {
  filename: string;
  localPath: string;
  recordCount: number;
  status: "processed" | "skipped" | "failed" | "dupe";
  issues: ImportIssue[];
  processedAt: string;
}

export interface ProcessingDefer {
  interval?: number;
  cron?: string;
  backoff?: number;
}
