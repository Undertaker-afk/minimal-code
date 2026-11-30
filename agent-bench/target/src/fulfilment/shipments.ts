import { nowIso, type Platform } from "../platform/platform";
import type { CarrierId, TrackingStatus } from "../shipping";
import { nextEvent } from "../shipping/tracking";
import { IdSequence } from "../util/ids";
import { DomainError } from "../util/result";
import type { OrderRecords } from "./order-records";
import type { FulfilmentPorts, Shipment } from "./types";

/** Tracking statuses that mean the parcel has left the warehouse. */
const ON_THE_WAY: ReadonlySet<TrackingStatus> = new Set(["picked_up", "in_transit", "out_for_delivery", "exception"]);

export class Shipments {
  private byId = new Map<string, Shipment>();
  private byOrder = new Map<string, string>();
  private ids = new IdSequence("shp");

  constructor(
    private readonly p: Platform,
    private readonly records: OrderRecords,
    private readonly shipping: FulfilmentPorts["shipping"],
  ) {}

  forOrder(orderId: string): Shipment | undefined {
    const id = this.byOrder.get(orderId);
    return id ? this.byId.get(id) : undefined;
  }

  require(id: string): Shipment {
    const s = this.byId.get(id);
    if (!s) throw DomainError.notFound("shipment", id);
    return s;
  }

  /** Books a parcel for a paid order with the chosen (or overridden) carrier; marks the order packed. */
  create(orderId: string, carrier?: CarrierId): Shipment {
    const order = this.records.require(orderId);
    if (this.byOrder.has(orderId)) throw DomainError.conflict(`order ${orderId} already has a shipment`);
    if (order.status !== "paid" && order.status !== "packed") throw DomainError.conflict(`order ${orderId} is ${order.status}, not ready to ship`);
    const chosen = carrier ?? order.shipping.carrier;
    const estimate = this.shipping.estimate(chosen, order.address.country);
    if (!estimate) throw new DomainError("unprocessable", `${chosen} does not deliver to ${order.address.country}`);

    const at = nowIso(this.p);
    const shipment: Shipment = {
      id: this.ids.take(),
      orderId,
      carrier: chosen,
      trackingNumber: this.shipping.issueTrackingNumber(chosen),
      status: "label_created",
      events: [nextEvent([], "label_created", at)],
      estimate,
      createdAt: at,
    };
    if (order.status === "paid") this.records.transition(orderId, "packed");
    this.byId.set(shipment.id, shipment);
    this.byOrder.set(orderId, shipment.id);
    this.p.bus.emit("shipment.created", { shipmentId: shipment.id, orderId, carrier: chosen, trackingNumber: shipment.trackingNumber, at });
    return shipment;
  }

  /** Appends a carrier scan and keeps the order status in step with the parcel. */
  addEvent(shipmentId: string, status: TrackingStatus, location?: string): Shipment {
    const s = this.require(shipmentId);
    const event = nextEvent(s.events, status, nowIso(this.p), location);
    s.events.push(event);
    s.status = status;
    this.syncOrder(s.orderId, status);
    this.p.bus.emit("shipment.updated", { shipmentId, orderId: s.orderId, status, at: event.at });
    return s;
  }

  private syncOrder(orderId: string, status: TrackingStatus): void {
    const current = this.records.require(orderId).status;
    if (current === "packed" && (ON_THE_WAY.has(status) || status === "delivered")) this.records.transition(orderId, "shipped");
    if (status === "delivered" && this.records.require(orderId).status === "shipped") this.records.transition(orderId, "delivered");
  }
}
