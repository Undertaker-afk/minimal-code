import { assertCents, type Cents } from "../money";
import { DomainError } from "../util/result";
import { IdSequence } from "../util/ids";
import { nowIso, type Platform } from "../platform/platform";
import { CampaignBook } from "./campaigns";
import { PointsLedger } from "./ledger";
import { earnMultiplierForTier } from "./tier-multipliers";
import { qualificationWindow, tierFromPoints, tierRank, TIER_ORDER } from "./tiers";
import type {
  Campaign,
  EarnLine,
  EarnRequest,
  EarnResult,
  LoyaltyAccount,
  LoyaltyTier,
  PointsEntry,
  RedeemRequest,
  RedeemResult,
  TierProgress,
} from "./types";

interface EarnRuleInput {
  id?: string;
  name: string;
  kind: "per_eur" | "flat_bonus" | "multiplier";
  pointsPerEur?: number;
  multiplier?: number;
  bonusPoints?: number;
  category?: string;
  sku?: string;
  minSubtotal?: Cents;
  active?: boolean;
  startsAt?: string;
  endsAt?: string;
  priority?: number;
}

interface InternalEarnRule extends EarnRuleInput {
  id: string;
  active: boolean;
  priority: number;
}

export class LoyaltyService {
  private readonly accounts = new Map<string, LoyaltyAccount>();
  private readonly byCustomer = new Map<string, string>();
  private readonly ledger = new PointsLedger();
  private readonly campaigns: CampaignBook;
  private readonly ids = new IdSequence("loy");
  private readonly ruleIds = new IdSequence("ler");
  private readonly earnRules = new Map<string, InternalEarnRule>();

  constructor(private readonly platform: Platform) {
    this.campaigns = new CampaignBook(platform);
  }

  enroll(customerId: string, email?: string): LoyaltyAccount {
    const cleanId = must(customerId, "customerId");
    const existingId = this.byCustomer.get(cleanId);
    if (existingId) return { ...this.accounts.get(existingId)! };
    const now = nowIso(this.platform);
    const account: LoyaltyAccount = {
      id: this.ids.take(),
      customerId: cleanId,
      email: clean(email),
      pointsBalance: 0,
      reservedPoints: 0,
      tier: "bronze",
      lifetimeEarned: 0,
      lifetimeRedeemed: 0,
      tierWindow: null,
      enrolledAt: now,
      updatedAt: now,
    };
    this.accounts.set(account.id, account);
    this.byCustomer.set(cleanId, account.id);
    return { ...account };
  }

  getByCustomer(customerId: string): LoyaltyAccount {
    const id = this.byCustomer.get(must(customerId, "customerId"));
    if (!id) throw DomainError.notFound("loyalty account", customerId);
    return { ...this.accounts.get(id)! };
  }

  getAccount(id: string): LoyaltyAccount {
    const account = this.accounts.get(id);
    if (!account) throw DomainError.notFound("loyalty account", id);
    return { ...account };
  }

  listAccounts(): LoyaltyAccount[] {
    return [...this.accounts.values()].map((a) => ({ ...a }));
  }

  addEarnRule(input: EarnRuleInput): InternalEarnRule {
    const name = must(input.name, "name");
    const rule: InternalEarnRule = {
      ...input,
      id: input.id?.trim() || this.ruleIds.take(),
      name,
      active: input.active ?? true,
      priority: input.priority ?? 100,
      minSubtotal: input.minSubtotal !== undefined ? assertCents(input.minSubtotal, "minSubtotal") : undefined,
    };
    this.earnRules.set(rule.id, rule);
    return { ...rule };
  }

  listEarnRules(): InternalEarnRule[] {
    return [...this.earnRules.values()].map((r) => ({ ...r }));
  }

  earn(input: EarnRequest & { at?: string }): EarnResult & { earned: number } {
    const customerId = must(input.customerId, "customerId");
    const account = this.ensureAccount(customerId);
    const at = input.at ?? nowIso(this.platform);
    if (!Array.isArray(input.lines) || input.lines.length === 0) {
      throw DomainError.invalid("earn requires at least one line");
    }

    const activeRules = [...this.earnRules.values()]
      .filter((r) => r.active)
      .filter((r) => !r.startsAt || at >= r.startsAt)
      .filter((r) => !r.endsAt || at <= r.endsAt)
      .sort((a, b) => a.priority - b.priority);

    let basePoints = 0;
    let bonusPoints = 0;

    const lines = input.lines.map((line) => {
      const subtotal = assertCents(line.unitPrice, "unitPrice") * line.qty;
      if (line.qty < 1) throw DomainError.invalid("qty must be >= 1");
      let lineBase = 0;
      let lineBonus = 0;
      let appliedRuleId: string | undefined;
      const matching = activeRules.filter((r) => matchesRule(r, line, subtotal));
      if (matching.length === 0) {
        lineBase = Math.round((subtotal / 100) * 1 * earnMultiplierForTier(account.tier));
      } else {
        for (const rule of matching) {
          appliedRuleId = appliedRuleId ?? rule.id;
          if (rule.kind === "per_eur") {
            lineBase += Math.round((subtotal / 100) * (rule.pointsPerEur ?? 1) * earnMultiplierForTier(account.tier));
          } else if (rule.kind === "multiplier") {
            lineBase += Math.round((subtotal / 100) * (rule.multiplier ?? 1) * earnMultiplierForTier(account.tier));
          } else if (rule.kind === "flat_bonus") {
            lineBonus += rule.bonusPoints ?? 0;
          }
        }
        if (lineBase === 0 && !matching.some((r) => r.kind === "flat_bonus")) {
          lineBase = Math.round((subtotal / 100) * 1 * earnMultiplierForTier(account.tier));
        }
      }
      basePoints += lineBase;
      bonusPoints += lineBonus;
      return {
        sku: line.sku,
        category: line.category,
        subtotal: subtotal as Cents,
        basePoints: lineBase,
        tierMultiplier: earnMultiplierForTier(account.tier),
        campaignBonus: 0,
        totalPoints: lineBase + lineBonus,
        appliedRuleId,
      };
    });

    const campaignAwards = this.campaigns.awardForLines(account, input.lines, at, basePoints);
    const campaignBonus = campaignAwards.reduce((s, a) => s + a.bonusPoints, 0);
    bonusPoints += campaignBonus;
    if (campaignBonus > 0 && lines.length > 0) {
      lines[0]!.campaignBonus += campaignBonus;
      lines[0]!.totalPoints += campaignBonus;
    }

    const totalPoints = basePoints + bonusPoints;
    const updated = this.applyEarn(account, totalPoints, at, input.orderId);

    const entries = this.ledger.forAccount(updated.id);
    return {
      accountId: updated.id,
      customerId: updated.customerId,
      orderId: input.orderId,
      earned: totalPoints,
      tier: updated.tier,
      balance: updated.pointsBalance,
      account: { ...updated },
      basePoints,
      bonusPoints,
      totalPoints,
      lines: lines.map((l) => ({ ...l, totalPoints: l.basePoints + l.campaignBonus })),
      campaignAwards,
      entries,
    } as EarnResult & { earned: number; account: LoyaltyAccount; basePoints: number; bonusPoints: number; totalPoints: number };
  }

  redeem(input: RedeemRequest): RedeemResult & { value: Cents; discount: Cents } {
    const customerId = must(input.customerId, "customerId");
    const account = this.ensureAccount(customerId);
    const points = input.points;
    if (!Number.isInteger(points) || points <= 0) {
      throw DomainError.invalid("points must be a positive integer", [{ path: "points", message: "must be > 0" }]);
    }
    if (points > account.pointsBalance) {
      throw DomainError.invalid("insufficient points balance", [
        { path: "points", message: `max ${account.pointsBalance}` },
      ]);
    }
    const at = input.at ?? nowIso(this.platform);
    const nextBalance = account.pointsBalance - points;
    // 1 point = 1 discount cent (or 1 cent per point)
    const value = points as unknown as Cents;
    const discount = points as unknown as Cents;
    this.ledger.append({
      accountId: account.id,
      customerId: account.customerId,
      kind: "redeem",
      delta: -points,
      balanceAfter: nextBalance,
      orderId: input.orderId,
      reference: input.reason,
      at,
    });
    const updated: LoyaltyAccount = {
      ...account,
      pointsBalance: nextBalance,
      lifetimeRedeemed: account.lifetimeRedeemed + points,
      updatedAt: at,
    };
    this.accounts.set(updated.id, updated);
    return {
      accountId: updated.id,
      customerId: updated.customerId,
      points,
      value,
      discount,
      balance: updated.pointsBalance,
      tier: updated.tier,
    };
  }

  burn(input: RedeemRequest): RedeemResult & { burned: number; pointsBurned: number; discount: Cents; account: LoyaltyAccount } {
    const result = this.redeem(input);
    const account = this.getByCustomer(input.customerId);
    return { ...result, burned: result.points, pointsBurned: result.points, discount: result.value, account };
  }

  adjust(customerId: string, delta: number, reason?: string, note?: string): LoyaltyAccount {
    const account = this.ensureAccount(must(customerId, "customerId"));
    if (!Number.isInteger(delta) || delta === 0) {
      throw DomainError.invalid("adjustment delta must be a non-zero integer");
    }
    const at = nowIso(this.platform);
    const nextBalance = account.pointsBalance + delta;
    if (nextBalance < 0) {
      throw DomainError.invalid("adjustment would make balance negative");
    }
    this.ledger.append({
      accountId: account.id,
      customerId: account.customerId,
      kind: "adjust",
      delta,
      balanceAfter: nextBalance,
      reference: reason,
      note,
      at,
    });
    const nextTier = this.resolveTier(account, nextBalance, delta > 0 ? delta : 0, at);
    const updated: LoyaltyAccount = {
      ...account,
      pointsBalance: nextBalance,
      lifetimeEarned: delta > 0 ? account.lifetimeEarned + delta : account.lifetimeEarned,
      tier: nextTier.tier,
      tierWindow: nextTier.window,
      updatedAt: at,
    };
    this.accounts.set(updated.id, updated);
    return { ...updated };
  }

  createCampaign(input: any): Campaign {
    return this.campaigns.create(input);
  }

  listCampaigns(): Campaign[] {
    return this.campaigns.list();
  }

  getCampaign(id: string): Campaign {
    return this.campaigns.get(id);
  }

  updateCampaign(id: string, patch: any): Campaign {
    return this.campaigns.update(id, patch);
  }

  removeCampaign(id: string): void {
    this.campaigns.remove(id);
  }

  listLedger(customerId: string): PointsEntry[] {
    const account = this.ensureAccount(must(customerId, "customerId"));
    return this.ledger.forAccount(account.id);
  }

  progress(customerId: string): TierProgress {
    const account = this.ensureAccount(must(customerId, "customerId"));
    const qualifying = account.tierWindow?.qualifyingPoints ?? account.lifetimeEarned;
    const currentRank = tierRank(account.tier);
    const nextTier = currentRank < TIER_ORDER.length - 1 ? TIER_ORDER[currentRank + 1]! : null;
    const nextThreshold = nextTier ? thresholdFor(nextTier) : null;
    return {
      tier: account.tier,
      nextTier,
      qualifyingPoints: qualifying,
      pointsToNextTier: nextThreshold !== null ? Math.max(0, nextThreshold - qualifying) : null,
      windowEndsAt: account.tierWindow?.endsAt ?? null,
    };
  }

  summary(customerId: string): { account: LoyaltyAccount; progress: TierProgress; recentEntries: PointsEntry[]; activeCampaigns: Campaign[]; nextTier: LoyaltyTier | null; pointsToNextTier: number | null } {
    const account = this.ensureAccount(must(customerId, "customerId"));
    const progress = this.progress(customerId);
    const recentEntries = this.ledger.forAccount(account.id).slice(-10);
    const activeCampaigns = this.campaigns.activeAt(nowIso(this.platform), account.tier);
    return { account, progress, recentEntries, activeCampaigns, nextTier: progress.nextTier, pointsToNextTier: progress.pointsToNextTier };
  }

  suspend(customerId: string, reason?: string): LoyaltyAccount {
    const account = this.ensureAccount(must(customerId, "customerId"));
    const updated: LoyaltyAccount = {
      ...account,
      suspendedAt: nowIso(this.platform),
      suspensionReason: clean(reason),
      updatedAt: nowIso(this.platform),
    };
    this.accounts.set(updated.id, updated);
    return { ...updated };
  }

  reinstate(customerId: string): LoyaltyAccount {
    const account = this.ensureAccount(must(customerId, "customerId"));
    const { suspendedAt: _, suspensionReason: __, ...rest } = account as any;
    const updated: LoyaltyAccount = { ...rest, updatedAt: nowIso(this.platform) };
    this.accounts.set(updated.id, updated);
    return { ...updated };
  }

  private ensureAccount(customerId: string): LoyaltyAccount {
    const id = this.byCustomer.get(customerId);
    if (id) return this.accounts.get(id)!;
    return this.enroll(customerId);
  }

  private applyEarn(account: LoyaltyAccount, points: number, at: string, orderId?: string): LoyaltyAccount {
    const nextBalance = account.pointsBalance + points;
    this.ledger.append({
      accountId: account.id,
      customerId: account.customerId,
      kind: "earn",
      delta: points,
      balanceAfter: nextBalance,
      orderId,
      at,
    });
    const nextTier = this.resolveTier(account, nextBalance, points, at);
    const updated: LoyaltyAccount = {
      ...account,
      pointsBalance: nextBalance,
      lifetimeEarned: account.lifetimeEarned + points,
      tier: nextTier.tier,
      tierWindow: nextTier.window,
      updatedAt: at,
    };
    this.accounts.set(updated.id, updated);
    return updated;
  }

  private resolveTier(
    account: LoyaltyAccount,
    _balance: number,
    qualifyingDelta: number,
    at: string,
  ): { tier: LoyaltyTier; window: LoyaltyAccount["tierWindow"] } {
    const prevQualifying = account.tierWindow?.qualifyingPoints ?? 0;
    const windowActive = account.tierWindow ? at <= account.tierWindow.endsAt : false;
    const qualifying = windowActive ? prevQualifying + qualifyingDelta : (account.tierWindow ? prevQualifying + qualifyingDelta : qualifyingDelta);
    const tier = tierFromPoints(qualifying);
    const window = qualificationWindow(at, qualifying, tier);
    return { tier, window };
  }
}

function matchesRule(rule: InternalEarnRule, line: EarnLine, subtotal: Cents): boolean {
  if (rule.sku && rule.sku !== line.sku) return false;
  if (rule.category && rule.category !== line.category) return false;
  if (rule.minSubtotal !== undefined && subtotal < rule.minSubtotal) return false;
  return true;
}

function must(value: string, field: string): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    throw DomainError.invalid(`${field} is required`, [{ path: field, message: "required" }]);
  }
  return value.trim();
}

function clean(value?: string): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  return trimmed.length ? trimmed : undefined;
}

function thresholdFor(tier: LoyaltyTier): number {
  switch (tier) {
    case "bronze": return 0;
    case "silver": return 1_000;
    case "gold": return 5_000;
    case "platinum": return 10_000;
  }
}
