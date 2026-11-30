import { expect, test } from "bun:test";
import { readCsvRecords, readCsvTable } from "../../src/import/csv-reader";

test("handles quotes, escaped quotes, CRLF and multi-line fields with line numbers", () => {
  const text = 'a,b\r\n"x, y","say ""hi"""\r\n\r\n"multi\nline",z\n3,4';
  expect(readCsvRecords(text)).toEqual([
    { line: 1, fields: ["a", "b"] },
    { line: 2, fields: ["x, y", 'say "hi"'] },
    { line: 4, fields: ["multi\nline", "z"] },
    { line: 6, fields: ["3", "4"] },
  ]);
});

test("strips a BOM and keeps trailing empty fields", () => {
  expect(readCsvRecords("﻿a,b,\n")).toEqual([{ line: 1, fields: ["a", "b", ""] }]);
});

test("rejects an unterminated quote", () => {
  expect(() => readCsvRecords('a\n"open,b\nc')).toThrow("line 2");
});

test("table reader reports missing columns and normalises headers", () => {
  expect(() => readCsvTable("sku,name\n", ["sku", "price"])).toThrow("missing column(s): price");
  expect(readCsvTable(" SKU ,Name\nA1, x \n", ["sku"]).rows).toEqual([{ line: 2, values: { sku: "A1", name: "x" } }]);
});
