import { expect, test } from "bun:test";
import { parseProducts, splitLine } from "../../src/csv";

test("splitLine handles quotes", () => {
  expect(splitLine(`a,"b, c",d`)).toEqual(["a", "b, c", "d"]);
  expect(splitLine(`"say ""hi""",x`)).toEqual([`say "hi"`, "x"]);
  expect(splitLine(` a , "  padded  " ,b`)).toEqual(["a", "  padded  ", "b"]);
  expect(splitLine(`a,,""`)).toEqual(["a", "", ""]);
  expect(splitLine(`a,b,`)).toEqual(["a", "b", ""]);
});

test("unterminated quote throws", () => {
  expect(() => splitLine(`a,"oops`)).toThrow(/unterminated quote/i);
});

test("parseProducts with quoted names", () => {
  const csv = `sku,name,category,price,tags\nX-1,"Mug, large",kitchen,12.5,"a|b"\nX-2,"The ""Best"" Tea",tea,3,\n`;
  const ps = parseProducts(csv);
  expect(ps[0]).toEqual({ sku: "X-1", name: "Mug, large", category: "kitchen", price: 1250, tags: ["a", "b"] });
  expect(ps[1].name).toBe(`The "Best" Tea`);
});

test("parse error mentions the line number", () => {
  expect(() => parseProducts(`sku,name,category,price,tags\nA,B,c,1,\nC,"D,e,2,`)).toThrow(/line 3/);
});
