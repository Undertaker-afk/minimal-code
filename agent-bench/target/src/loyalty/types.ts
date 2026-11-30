import type { Cents } from "../money";

export type LoyaltyTier = "bronze" | "silver" | "gold" | "platinum";

export interface EarnRule {
  id: string;
  name: string;
  pointsPerEur: number;
  category?: string;
  sku?: string;
  minSubtotal?: Cents;
  active: boolean;
  startsAt?: string;
  endsAt?: string;
  priority: number;
}

export interface EarnLine {
  sku: string;
  category?: string;
  unitPrice: Cents;
  qty: number;
}

export interface EarnRequest {
  customerId: string;
  orderId?: string;
  lines: EarnLine[];
  at?: string;
}

export type PointsEntryKind = "earn" | "redeem" | "adjust" | "expire" | "reserve" | "release";
export interface PointsEntry {
  id: string;
  accountId: string;
  customerId: string;
  kind: PointsEntryKind;
  delta: number;
  balanceAfter: number;
  orderId?: string;
  reference?: string;
  note?: string;
  at: string;
  expiresAt?: string;
}

export interface TierProgress {
  tier: LoyaltyTier;
  nextTier: LoyaltyTier | null;
  qualifyingPoints: number;
  pointsToNextTier: number | null;
  windowEndsAt: string | null;
}

export interface ReserveRequest {
  customerId: string;
  points: number;
  orderId?: string;
  reference?: string;
  at?: string;
}

export interface ReleaseRequest {
  customerId: string;
  points: number;
  orderId?: string;
  reference?: string;
  at?: string;
}

export interface LoyaltyFilters {
  tier?: LoyaltyTier;
  minBalance?: number;
  maxBalance?: number;
  suspended?: boolean;
}

export interface LoyaltySummary {
  account: LoyaltyAccount;
  progress: TierProgress;
  recentEntries: PointsEntry[];
  activeCampaigns: Campaign[];
}

export interface EarnResult {
  accountId: string;
  customerId: string;
  orderId?: string;
  earned: number;
  tier: LoyaltyTier;
  balance: number;
  basePoints?: number;
  bonusPoints?: number;
  totalPoints?: number;
  account?: LoyaltyAccount;
  lines: EarnBreakdownLine[];
  campaignAwards: CampaignAward[];
  entries?: PointsEntry[];
}

export interface EarnBreakdownLine {
  sku: string;
  category?: string;
  subtotal: Cents;
  basePoints: number;
  tierMultiplier: number;
  campaignBonus: number;
  totalPoints: number;
  appliedRuleId?: string;
}

export interface RedeemRequest {
  customerId: string;
  orderId?: string;
  points: number;
  reason?: string;
  at?: string;
}

export interface RedeemResult {
  accountId: string;
  customerId: string;
  points: number;
  value: Cents;
  balance: number;
  tier: LoyaltyTier;
}

export interface BurnResult {
  burned: number;
  pointsBurned: number;
  discount: Cents;
  account: LoyaltyAccount;
}

export interface LoyaltyAccount {
  id: string;
  customerId: string;
  email?: string;
  pointsBalance: number;
  reservedPoints: number;
  tier: LoyaltyTier;
  lifetimeEarned: number;
  lifetimeRedeemed: number;
  tierWindow: TierWindow | null;
  enrolledAt: string;
  updatedAt: string;
  suspendedAt?: string;
  suspensionReason?: string;
}

export interface TierThreshold {
  tier: LoyaltyTier;
  minQualifyingPoints: number;
}

export interface TierWindow {
  startsAt: string;
  endsAt: string;
  qualifyingPoints: number;
}

export interface Campaign {
  id: string;
  name: string;
  description?: string;
  active: boolean;
  startsAt?: string;
  endsAt?: string;
  minTier?: LoyaltyTier;
  bonusPointsPerEur: number;
  category?: string;
  sku?: string;
  multiBuy?: MultiBuyReward;
  minSubtotal?: Cents;
  maxAwardsPerOrder?: number;
  createdAt: string;
  updatedAt: string;
}

export interface MultiBuyReward {
  buyQty: number;
  bonusPoints: number;
  sku?: string;
  category?: string;
}

export interface CampaignAward {
  campaignId: string;
  campaignName: string;
  bonusPoints: number;
  reason: string;
}

export type PointsExpirySweepResult = {
  accountsScanned: number;
  entriesExpired: number;
  pointsExpired: number;
};
