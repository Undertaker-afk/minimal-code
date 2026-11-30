/** Wire shapes of the core and /api endpoints the storefront consumes. Money is integer cents. */

export interface Product {
  sku: string;
  name: string;
  category: string;
  price: number;
  tags: string[];
}

export interface PageOf<T> {
  items: T[];
  total: number;
  limit: number;
  offset: number;
}

export type Discount =
  | { kind: "percentage"; code: string; percent: number; category?: string }
  | { kind: "fixed"; code: string; amount: number; minSubtotal?: number };

export interface Totals {
  subtotal: number;
  discount: number;
  total: number;
}

export interface ServerCartLine {
  sku: string;
  category: string;
  unitPrice: number;
  qty: number;
}

export interface ServerCart {
  id: string;
  items: ServerCartLine[];
  totals: Totals;
}

export interface Order {
  id: string;
  cartId: string;
  lines: ServerCartLine[];
  totals: Totals;
  createdAt: string;
}

export interface ShippingRate {
  id: string;
  carrier: string;
  service: string;
  price: number;
  minDays: number;
  maxDays: number;
  earliest: string;
  latest: string;
}

export interface TaxBreakdown {
  net: number;
  vat: number;
  gross: number;
  lines: { rate: number; net: number; vat: number; gross: number }[];
  reverseCharge: boolean;
}

export interface Address {
  id: string;
  label?: string;
  name: string;
  line1: string;
  line2?: string;
  city: string;
  postalCode: string;
  country: string;
  isDefault: boolean;
}

export interface Country {
  code: string;
  name: string;
  zone: string;
}

export interface User {
  id: string;
  email: string;
  role: "customer" | "staff" | "admin";
  customerId?: string;
  name: string;
}

export interface Customer {
  id: string;
  email: string;
  name: string;
  phone?: string;
  marketingOptIn: boolean;
  createdAt: string;
  segment?: string;
}

export interface PaymentIntent {
  id: string;
  orderId: string;
  amount: number;
  status: string;
  method: "card" | "invoice";
  failureReason?: string;
  card?: { brand: string; last4: string };
  invoice?: { number: string; dueDate: string };
}

export interface TrackingEvent {
  at: string;
  status: string;
  location?: string;
  description: string;
}

export interface OrderDetails {
  order: Order;
  status: string;
  email: string;
  name: string;
  address: { line1: string; line2?: string; city: string; postalCode: string; country: string };
  shipping: { rateId: string; carrier: string; service: string; price: number; free: boolean };
  tax: TaxBreakdown;
  grandTotal: number;
  payment?: { status: string; method: string };
  shipment?: {
    carrier: string;
    trackingNumber: string;
    status: string;
    events: TrackingEvent[];
    estimate: { earliest: string; latest: string };
  };
  history: { at: string; from: string; to: string }[];
}

export interface OrderSummaryRow {
  id: string;
  createdAt: string;
  status: string;
  grandTotal: number;
  itemCount: number;
}
