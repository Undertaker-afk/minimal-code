import type { Cents } from "../money";
import { allocate, vatFromGross } from "./rounding";

export interface PricedLine {
  unitPrice: Cents;
  qty: number;
  /** VAT rate in percent. */
  rate: number;
}

export interface LineTotals {
  rate: number;
  net: Cents;
  vat: Cents;
  gross: Cents;
}

/**
 * Turns VAT-inclusive lines into net/vat/gross after spreading `discount` across the lines
 * in proportion to their value. With `zeroRated` the net price is charged without VAT
 * (reverse charge, exports): VAT is still computed at the line rate to find the net, then dropped.
 */
export function calcLineTotals(lines: readonly PricedLine[], discount: Cents = 0, zeroRated = false): LineTotals[] {
  const values = lines.map((l) => l.unitPrice * l.qty);
  const subtotal = values.reduce((a, b) => a + b, 0);
  const shares = allocate(Math.min(Math.max(discount, 0), subtotal), values);
  return lines.map((l, i) => {
    const gross = values[i] - shares[i];
    const vat = vatFromGross(gross, l.rate);
    const net = gross - vat;
    return zeroRated ? { rate: 0, net, vat: 0, gross: net } : { rate: l.rate, net, vat, gross };
  });
}
