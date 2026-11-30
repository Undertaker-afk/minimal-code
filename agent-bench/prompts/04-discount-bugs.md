---
id: "04"
title: Fix discount calculation bugs from a bug report
difficulty: 4
category: bugfix
checks: checks/04
---
Bug report from support:

> 1. Our "€3 off orders of €25 or more" code (`minSubtotal: 2500`) does nothing
>    when the cart is exactly €25.00.
> 2. A customer stacked a big fixed voucher on a percentage code and the cart
>    total became negative.

Find and fix the causes in `src/discounts.ts`. Expected rules:

- A fixed discount with `minSubtotal` applies when `subtotal >= minSubtotal`.
- All discounts are computed against the original subtotal, so the order of
  discounts in the list must not change the result.
- The total never goes below zero. When the discounts add up to more than the
  subtotal, the reported `discount` equals the subtotal and `total` is 0.

Add regression tests. `bun test` must pass.
