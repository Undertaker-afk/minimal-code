import type { CustomerPort, CustomerRow } from "../../src/import";

/** Minimal in-memory stand-in for the customers domain. */
export function fakeCustomers(): CustomerPort & { rows: CustomerRow[] } {
  const rows: CustomerRow[] = [];
  return {
    rows,
    create(input) {
      const row = { id: `cus_${rows.length + 1}`, marketingOptIn: false, createdAt: "2026-01-05T09:00:00.000Z", ...input };
      rows.push(row);
      return row;
    },
    findByEmail: (email) => rows.find((r) => r.email === email),
    list: () => rows,
  };
}
