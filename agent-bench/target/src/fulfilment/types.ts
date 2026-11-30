import type { Cents } from "../money";
import type { Order } from "../orders";
import type { CarrierId, DeliveryWindow, ShippingModule, TrackingEvent, TrackingStatus } from "../shipping";

export type OrderStatus = "pending_payment" | "paid" | "packed" | "shipped" | "delivered" | "cancelled" | "refunded";

export interface Address {
  line1: string;
  line2?: string;
  city: string;
  postalCode: string;
  country: string;
}

export interface OrderLine {
  sku: string;
  category: string;
  unitPrice: Cents;
  qty: number;
}

/** VAT breakdown as computed by the tax domain (received through a port). */
export interface TaxBreakdown {
  net: Cents;
  vat: Cents;
  gross: Cents;
  lines: { rate: number; net: Cents; vat: Cents; gross: Cents }[];
  reverseCharge: boolean;
}

export interface PaymentSummary {
  id: string;
  status: string;
  method: string;
  amount: Cents;
  refunded: Cents;
}

export interface FreeShippingInput {
  lines: OrderLine[];
  goodsTotal: Cents;
  country: string;
  couponCodes: string[];
}

/** Callbacks into the domains fulfilment depends on; wired by the composition root. */
export interface FulfilmentPorts {
  shipping: Pick<ShippingModule, "rate" | "estimate" | "issueTrackingNumber">;
  taxBreakdown(lines: { category: string; unitPrice: Cents; qty: number }[], country: string, discount: Cents): TaxBreakdown;
  isFreeShipping(input: FreeShippingInput): boolean;
  paymentFor(orderId: string): PaymentSummary | undefined;
}

export interface ShippingChoice {
  rateId: string;
  carrier: CarrierId;
  service: string;
  price: Cents;
  free: boolean;
}

export interface StatusChange {
  at: string;
  from: OrderStatus;
  to: OrderStatus;
}

/** Everything fulfilment knows about a core order beyond its lines and totals. */
export interface OrderRecord {
  orderId: string;
  customerId?: string;
  email: string;
  name: string;
  address: Address;
  shipping: ShippingChoice;
  tax: TaxBreakdown;
  couponCodes: string[];
  goodsTotal: Cents;
  grandTotal: Cents;
  itemCount: number;
  status: OrderStatus;
  refunded: Cents;
  history: StatusChange[];
  registeredAt: string;
}

export interface Shipment {
  id: string;
  orderId: string;
  carrier: CarrierId;
  trackingNumber: string;
  status: TrackingStatus;
  events: TrackingEvent[];
  estimate: DeliveryWindow;
  createdAt: string;
}

export interface OrderDetails {
  order: Order;
  status: OrderStatus;
  email: string;
  name: string;
  address: Address;
  shipping: ShippingChoice;
  tax: TaxBreakdown;
  grandTotal: Cents;
  payment?: PaymentSummary;
  shipment?: Pick<Shipment, "id" | "carrier" | "trackingNumber" | "status" | "events" | "estimate">;
  history: StatusChange[];
}
