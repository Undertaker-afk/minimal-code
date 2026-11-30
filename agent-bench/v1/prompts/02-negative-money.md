---
id: "02"
title: Format negative money amounts
difficulty: 2
category: small-bugfix
checks: checks/02
---
`formatMoney()` in `src/money.ts` prints negative amounts wrongly (for example
`formatMoney(-150)` does not return `"-€1.50"`). Fix it so negative amounts are
shown with a leading minus sign before the euro sign, with the same thousands
grouping as positive amounts: `-150` → `"-€1.50"`, `-5` → `"-€0.05"`,
`-123456789` → `"-€1,234,567.89"`. Positive amounts must not change.
Add tests for this to `tests/money.test.ts`. `bun test` must pass.
