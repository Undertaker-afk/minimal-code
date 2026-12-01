import type { ContextFactory } from "../contexts";
import { createGiftCardContext } from "./../../giftcards";
import { createLoyaltyContext } from "./../../loyalty";
import { createSubscriptionContext } from "./../../subscriptions";

export const contexts: ContextFactory[] = [
  createGiftCardContext,
  createLoyaltyContext,
  createSubscriptionContext,
];
