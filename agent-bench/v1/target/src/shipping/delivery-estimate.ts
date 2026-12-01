import { addBusinessDays, isoDay, isWeekend, startOfDay } from "../util/dates";
import { holidaysAround } from "./holidays";

/** Orders placed after this hour (UTC) leave the warehouse the next business day. */
export const DISPATCH_CUTOFF_HOUR_UTC = 14;

export interface DeliveryWindow {
  earliest: string;
  latest: string;
}

/** The business day on which an order placed at `now` is handed to the carrier. */
export function dispatchDay(now: Date): Date {
  const holidays = holidaysAround(now);
  const today = startOfDay(now);
  const workingDay = !isWeekend(today) && !holidays.has(isoDay(today));
  if (workingDay && now.getUTCHours() < DISPATCH_CUTOFF_HOUR_UTC) return today;
  return addBusinessDays(today, 1, holidays);
}

export function estimateDelivery(now: Date, transit: readonly [number, number]): DeliveryWindow {
  const dispatch = dispatchDay(now);
  const holidays = holidaysAround(dispatch);
  return {
    earliest: isoDay(addBusinessDays(dispatch, transit[0], holidays)),
    latest: isoDay(addBusinessDays(dispatch, transit[1], holidays)),
  };
}
