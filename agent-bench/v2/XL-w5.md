# Worker w5 — crate `depot-shipping`

Your crate: `target/crates/depot-shipping/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
Shipping & logistics. Modules: address normalization and validation (country codes, postal code formats for DE/AT/CH/FR/NL/US/GB), parcel model (dimensions, weight, volumetric weight with carrier divisor), packing (pack order items into boxes from a box catalog: first-fit-decreasing by volume with weight limit), carriers (Carrier trait + 3-4 implementations with different zone/rate tables loaded from structs, surcharges for oversize/remote/fuel percentage), rate shopping (cheapest / fastest / best-value selection), zones (country -> zone mapping per carrier), transit-time estimation with business days and holidays calendar, tracking (tracking events, status derivation, timeline), labels (text label rendering, deterministic tracking-number with check digit), shipment manifest/end-of-day close, and a ShippingService facade.

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
