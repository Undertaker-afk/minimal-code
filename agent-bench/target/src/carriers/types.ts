export type CarrierId = "DHL" | "DPD" | "GLS" | "UPS";
export type ZoneId = "domestic" | "eu1" | "eu2" | "non_eu";
export type TrackingStatus = "label_created" | "picked_up" | "in_transit" | "out_for_delivery" | "delivered" | "exception" | "returned";

export interface ServiceDef {
  id: string;
  carrier: CarrierId;
  service: string;
  transit: Partial<Record<ZoneId, readonly [number, number]>>;
}

export interface CarrierAccount {
  carrier: CarrierId;
  accountNumber: string;
  active: boolean;
  contractRates: boolean;
  labelFormat: "pdf" | "zpl";
}

export interface PackedParcel {
  boxes: { name: string; grossGrams: number; chargeableGrams: number }[];
  weightGrams: number;
  chargeableGrams: number;
}

export interface CarrierQuote {
  carrier: CarrierId;
  service: string;
  serviceId: string;
  priceCents: number;
  minDays: number;
  maxDays: number;
  earliest: string;
  latest: string;
}

export interface LabelRequest {
  carrier: CarrierId;
  serviceId: string;
  destination: { line1: string; city: string; postalCode: string; country: string };
  parcel: PackedParcel;
}

export interface LabelPlan {
  carrier: CarrierId;
  serviceId: string;
  trackingNumber: string;
  labelFormat: "pdf" | "zpl";
  estimatedCostCents: number;
}

export interface TrackingEvent {
  at: string;
  status: TrackingStatus;
  location?: string;
  description: string;
  rawStatus?: string;
}

export interface NormalizedTracking {
  carrier: CarrierId;
  trackingNumber: string;
  status: TrackingStatus;
  events: TrackingEvent[];
  lastUpdated: string;
}