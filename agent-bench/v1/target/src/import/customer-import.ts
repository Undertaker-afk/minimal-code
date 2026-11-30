import { email as emailSchema } from "../util/schema";
import { readCsvTable } from "./csv-reader";
import { emptyReport, parseFlag, RowCheck, type ImportReport } from "./report";

export interface CustomerRow {
  id: string;
  email: string;
  name: string;
  phone?: string;
  marketingOptIn: boolean;
  createdAt: string;
  [extra: string]: unknown;
}

/** What import/export needs from the customers domain (wired by the integrator). */
export interface CustomerPort {
  create(input: { email: string; name: string; phone?: string; marketingOptIn?: boolean }): { id: string };
  findByEmail(email: string): { id: string } | undefined;
  list(): CustomerRow[];
}

const PHONE = /^\+?[0-9 ()/-]{5,20}$/;

/** Imports `email,name[,phone][,marketingOptIn]`; existing emails are skipped. */
export function importCustomers(customers: CustomerPort, csv: string, opts: { dryRun: boolean }): ImportReport {
  const table = readCsvTable(csv, ["email", "name"]);
  const report = emptyReport(opts.dryRun);
  const seen = new Set<string>();
  for (const { line, values } of table.rows) {
    const check = new RowCheck(line);
    const email = values.email.toLowerCase();
    if (!emailSchema().parse(email).ok) check.fail("email", "is not a valid email address");
    else if (seen.has(email)) check.fail("email", `duplicate email ${email} in file`);
    if (!values.name) check.fail("name", "is required");
    const phone = values.phone || undefined;
    if (phone && !PHONE.test(phone)) check.fail("phone", "has an invalid format");
    const marketingOptIn = parseFlag(values.marketingoptin ?? "");
    if (marketingOptIn === undefined) check.fail("marketingOptIn", "must be yes/no, true/false or 1/0");
    if (!check.ok) {
      report.errors.push(...check.issues);
      continue;
    }
    seen.add(email);
    if (customers.findByEmail(email)) {
      report.skipped++;
      report.notes.push({ line, field: "email", message: `${email} already exists; skipped` });
      continue;
    }
    if (!opts.dryRun) customers.create({ email, name: values.name, phone, marketingOptIn });
    report.created++;
  }
  return report;
}
