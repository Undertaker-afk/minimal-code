import type { ContextFactory } from "../contexts";
import { createAddressModule } from "../../addresses";
import { createCarrierModule } from "../../carriers";
import { createPickupModule } from "../../pickup";
import { createRoutingModule } from "../../routing";

/** Bounded contexts registered by this package group. */
export const contexts: ContextFactory[] = [
  (platform) => {
    const mod = createAddressModule(platform);
    return { name: "addresses", register: (router) => mod.register(router) };
  },
  (platform) => {
    const mod = createCarrierModule(platform);
    return { name: "carriers", register: (router) => mod.register(router) };
  },
  (platform) => {
    const mod = createPickupModule(platform);
    return { name: "pickup", register: (router) => mod.register(router) };
  },
  (platform) => {
    const mod = createRoutingModule(platform);
    return { name: "routing", register: (router) => mod.register(router) };
  },
];