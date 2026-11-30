export interface ImportIssue {
  line: number;
  field?: string;
  message: string;
}

export interface ImportReport {
  dryRun: boolean;
  created: number;
  updated: number;
  skipped: number;
  errors: ImportIssue[];
  /** Rows that were skipped on purpose (e.g. existing sku), with the reason. */
  notes: ImportIssue[];
}

export function emptyReport(dryRun: boolean): ImportReport {
  return { dryRun, created: 0, updated: 0, skipped: 0, errors: [], notes: [] };
}

/** Collects field problems for one row; the row is applied only if none were found. */
export class RowCheck {
  readonly issues: ImportIssue[] = [];
  constructor(readonly line: number) {}

  fail(field: string, message: string): void {
    this.issues.push({ line: this.line, field, message });
  }

  get ok(): boolean {
    return this.issues.length === 0;
  }
}

/** Parses yes/no style CSV flags (en + de); empty means false. */
export function parseFlag(raw: string): boolean | undefined {
  const v = raw.trim().toLowerCase();
  if (["", "0", "false", "no", "n", "nein"].includes(v)) return false;
  if (["1", "true", "yes", "y", "ja", "j"].includes(v)) return true;
  return undefined;
}
