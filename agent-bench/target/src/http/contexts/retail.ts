import type { ContextFactory } from "../contexts";
import { contexts as stores } from "../../stores";
import { contexts as pos } from "../../pos";
import { contexts as forecasting } from "../../forecasting";
import { contexts as pricingOps } from "../../pricing-ops";

/** Bounded contexts registered by this package group. */
export const contexts: ContextFactory[] = [...stores, ...pos, ...forecasting, ...pricingOps];
