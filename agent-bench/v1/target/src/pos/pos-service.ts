import { DomainError } from "../util/result";
import { IdSequence, humanCode } from "../util/ids";
import type { Cents } from "../money";
import type { Platform } from "../platform/platform";
import type { EventBus } from "../util/event-bus";
import type { ShopEvents } from "../platform/events";

/** Cash drawer state. */
export interface DrawerState {
  id: string;
  openedAt?: Date;
  closedAt?: Date;
  startAmount: Cents; // amount when last closed
  endAmount?: Cents; // amount when last opened/closed
  variances: Cents[]; // deviations from expected
}

/** POS shift. */
export interface PosShift {
  id: string;
  startedAt: Date;
  endedAt?: Date;
  drawer: DrawerState;
  salesTotal: Cents; // total sales during this shift
  notes?: string;
}

export type PosId = string;

/** Item sold at the POS. */
export interface PosSaleItem {
  sku: string;
  name: string;
  qty: number;
  unitPrice: Cents;
  total: Cents;
}

/** Complete POS sale/receipt. */
export interface PosSale {
  id: string;
  shiftId: string;
  customerId?: string;
  items: PosSaleItem[];
  subtotal: Cents;
  tax: Cents;
  discount: Cents;
  total: Cents;
  paymentReceived: Cents;
  change: Cents;
  drawerEndAmount: Cents;
  createdAt: Date;
}

/** Errors for the POS domain. */
export class PosError extends DomainError {
  constructor(kind: "invalid" | "not_found" | "conflict" | "unauthorized" | "forbidden" | "rate_limited" | "too_large" | "unprocessable", message: string, issues: { path: string; message: string }[] = []) {
    super(kind, message, issues);
  }
}

export class PosNotFoundError extends PosError {
  constructor(id: string) {
    super("not_found", `POS shift not found: ${id}`);
  }
}

export class PosValidationError extends PosError {
  constructor(issues: { path: string; message: string }[]) {
    super("invalid", "POS validation failed", issues);
  }
}

export class PosDrawerError extends PosError {
  constructor(message: string) {
    super("invalid", `drawer error: ${message}`);
  }
}

export interface DrawerCount {
  shiftId: string;
  startAmount: Cents;
  endAmount: Cents;
  variance: Cents;
  overage: boolean; // true if end > expected
}

/** Service managing POS registers, shifts, and cash drawer counts. */
export class PosService {
  private shifts = new Map<PosId, PosShift>();
  private drawers = new Map<PosId, DrawerState>();
  sales = new Map<string, PosSale>();
  private ids = new IdSequence("shift");
  private drawerIdSeq = new IdSequence("drawer");

  constructor() {
    // no default shift; a shift must be explicitly opened
  }

  /** Open a new shift. */
  openShift(startAmount: Cents, notes?: string): PosShift {
    const id = this.ids.take();
    const drawerId = this.drawerIdSeq.take();
    const drawer: DrawerState = {
      id: drawerId,
      startAmount,
      variances: [],
    };
    const shift: PosShift = {
      id,
      startedAt: new Date(),
      drawer,
      salesTotal: 0,
      notes,
    };
    this.shifts.set(id, shift);
    this.drawers.set(id, drawer);
    return shift;
  }

  /** Close the current shift and finalize drawer counts. */
  closeShift(): { shift: PosShift; drawerCount: DrawerCount } {
    const activeId = Array.from(this.shifts.keys()).find((id) => this.shifts.get(id)?.endedAt == null);
    if (!activeId) {
      throw new PosNotFoundError("no active shift");
    }
    const shift = this.shifts.get(activeId)!;
    const drawer = this.drawers.get(activeId)!;
    shift.endedAt = new Date();
    shift.salesTotal; // already accumulated
    // compute drawer count
    const expected = drawer.startAmount + drawer.variances.reduce((a, b) => a + b, 0);
    const overage = drawer.endAmount !== undefined && drawer.endAmount > expected;
    const variance = drawer.endAmount !== undefined ? drawer.endAmount - expected : 0;
    const drawerCount: DrawerCount = {
      shiftId: activeId,
      startAmount: drawer.startAmount,
      endAmount: drawer.endAmount ?? drawer.startAmount,
      variance,
      overage,
    };
    return { shift, drawerCount };
  }

  /** Add a sale to the active shift. */
  addSale(shiftId: string, items: PosSaleItem[], subtotal: Cents, tax: Cents, discount: Cents, total: Cents, paymentReceived: Cents): PosSale {
    const shift = this.shifts.get(shiftId);
    if (!shift) throw new PosNotFoundError(shiftId);
    const id = humanCode(6, Math.random);
    const sale: PosSale = {
      id,
      shiftId,
      items,
      subtotal,
      tax,
      discount,
      total,
      paymentReceived,
      change: paymentReceived - total,
      drawerEndAmount: shift.drawer.endAmount ?? shift.drawer.startAmount,
      createdAt: new Date(),
    };
    this.sales.set(id, sale);
    shift.salesTotal += total;
    return sale;
  }

  /** Get a shift by ID. */
  getShift(shiftId: string): PosShift {
    const s = this.shifts.get(shiftId);
    if (!s) throw new PosNotFoundError(shiftId);
    return s;
  }

  /** List all shifts. */
  listShifts(): PosShift[] {
    return Array.from(this.shifts.values());
  }

  /** Get the drawer state for a shift. */
  getDrawer(shiftId: string): DrawerState {
    const d = this.drawers.get(shiftId);
    if (!d) throw new PosNotFoundError(shiftId);
    return d;
  }

  /** Set the end amount for the current drawer (called when closing). */
  setDrawerEndAmount(amount: Cents): void {
    const activeId = Array.from(this.shifts.keys()).find((id) => this.shifts.get(id)?.endedAt == null);
    if (!activeId) throw new PosNotFoundError("no active shift");
    this.drawers.get(activeId)!.endAmount = amount;
  }

  /** Record a drawer variance. */
  recordVariance(variance: Cents): void {
    const activeId = Array.from(this.shifts.keys()).find((id) => this.shifts.get(id)?.endedAt == null);
    if (!activeId) throw new PosNotFoundError("no active shift");
    this.drawers.get(activeId)!.variances.push(variance);
  }

  /** Get total sales for a customer across all shifts. */
  customerSales(customerId: string): PosSale[] {
    return Array.from(this.sales.values()).filter((s) => s.customerId === customerId);
  }

  /** Get sales for a shift. */
  getShiftSales(shiftId: string): PosSale[] {
    return Array.from(this.sales.values()).filter((s) => s.shiftId === shiftId);
  }

  /** Get all sales in a date range. */
  salesInRange(from: Date, to: Date): PosSale[] {
    return Array.from(this.sales.values()).filter((s) => {
      const created = s.createdAt;
      return created >= from && created <= to;
    });
  }
}