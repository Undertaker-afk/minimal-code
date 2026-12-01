export type PickupSlot = "morning" | "afternoon" | "evening";

export interface PickupRequest {
  address: { line1: string; city: string; postalCode: string; country: string };
  preferredSlot: PickupSlot;
  items: { sku: string; qty: number }[];
  carrier: string;
  notes?: string;
}

export interface PickupSlotAvailability {
  slot: PickupSlot;
  available: boolean;
  earliest: string;
  latest: string;
}

export interface PickupSchedule {
  id: string;
  address: string;
  slot: PickupSlot;
  scheduledAt: string;
  carrier: string;
  status: "pending" | "confirmed" | "completed" | "cancelled";
  trackingNumber?: string;
}