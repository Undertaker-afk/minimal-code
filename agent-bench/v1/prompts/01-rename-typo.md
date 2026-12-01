---
id: "01"
title: Fix a misspelled method name
difficulty: 1
category: rename
checks: checks/01
---
The method `Cart.calcualteTotals()` in `src/cart.ts` is misspelled. Rename it to
`calculateTotals()` and update every caller and test. Do not keep the old name
as an alias. `bun test` must pass.
