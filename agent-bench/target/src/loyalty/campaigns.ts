import { DomainError } from "../util/result";
import { IdSequence } from "../util/ids";
import { nowIso, type Platform } from "../platform/platform";
import type { Campaign, CampaignAward, EarnLine, LoyaltyAccount, LoyaltyTier, MultiBuyReward } from "./types";
import { tierRank } from "./tiers";

export class CampaignBook {
  private readonly campaigns = new Map<string, Campaign>();
  private readonly ids = new IdSequence("camp");

  constructor(private readonly platform: Platform) {}

  create(input: any): Campaign {
    const name = clean(input.name);
    if (!name) throw DomainError.invalid("campaign name is required");
    const now = nowIso(this.platform);
    const kind = input.kind ?? "multiplier";
    const bonusPointsPerEur = Number(input.bonusPointsPerEur ?? (kind === "per_eur" ? (input.bonusPoints ?? 0) : 0));
    const multiplier = Number(input.multiplier ?? (kind === "multiplier" ? 1 : 1));
    const bonusPoints = Number(input.bonusPoints ?? 0);

    let multiBuy: MultiBuyReward | undefined = normalizeMultiBuy(input.multiBuy);
    if (!multiBuy && kind === "flat_bonus" && bonusPoints > 0) {
      // Represent flat_bonus as a multi-buy-on-any-1 for simplicity in awards? No, better handle in award.
    }

    const campaign: Campaign = {
      id: this.ids.take(),
      name,
      description: clean(input.description),
      active: input.active ?? true,
      startsAt: normalizeDate(input.startsAt),
      endsAt: normalizeDate(input.endsAt),
      minTier: input.minTier,
      bonusPointsPerEur: Number.isFinite(bonusPointsPerEur) ? bonusPointsPerEur : 0,
      category: clean(input.category),
      sku: clean(input.sku),
      multiBuy,
      minSubtotal: input.minSubtotal !== undefined ? Number(input.minSubtotal) : undefined,
      maxAwardsPerOrder: normalizeMaxAwards(input.maxAwardsPerOrder),
      createdAt: now,
      updatedAt: now,
    };
    // store extra fields for legacy kinds
    (campaign as any).kind = kind;
    (campaign as any).multiplier = multiplier;
    (campaign as any).bonusPoints = bonusPoints;
    (campaign as any).minSpend = input.minSpend;
    this.campaigns.set(campaign.id, campaign);
    return { ...campaign };
  }

  get(id: string): Campaign {
    const c = this.campaigns.get(id);
    if (!c) throw DomainError.notFound("campaign", id);
    return { ...c };
  }

  list(): Campaign[] {
    return [...this.campaigns.values()].map((c) => ({ ...c }));
  }

  update(id: string, patch: any): Campaign {
    const current = this.campaigns.get(id);
    if (!current) throw DomainError.notFound("campaign", id);
    const next: Campaign = {
      ...current,
      ...patch,
      name: patch.name !== undefined ? (clean(patch.name) ?? current.name) : current.name,
      updatedAt: nowIso(this.platform),
    };
    (next as any).kind = patch.kind ?? (current as any).kind;
    (next as any).multiplier = patch.multiplier ?? (current as any).multiplier;
    (next as any).bonusPoints = patch.bonusPoints ?? (current as any).bonusPoints;
    this.campaigns.set(id, next);
    return { ...next };
  }

  remove(id: string): void {
    if (!this.campaigns.delete(id)) throw DomainError.notFound("campaign", id);
  }

  activeAt(at: string, tier: LoyaltyTier): Campaign[] {
    return [...this.campaigns.values()].filter((c) => isActive(c, at, tier)).map((c) => ({ ...c }));
  }

  awardForLines(account: LoyaltyAccount, lines: EarnLine[], at: string, basePoints: number): CampaignAward[] {
    const campaigns = this.activeAt(at, account.tier);
    const awards: CampaignAward[] = [];
    for (const c of campaigns) {
      const kind = (c as any).kind;
      const minSubtotal = c.minSubtotal ?? (c as any).minSpend ?? 0;
      const subtotal = lines.reduce((s, l) => s + l.unitPrice * l.qty, 0);
      if (minSubtotal > 0 && subtotal < minSubtotal) continue;
      let bonus = 0;
      let reason = "";
      if (kind === "multiplier") {
        const mult = Number((c as any).multiplier ?? 1);
        bonus = Math.round(basePoints * (mult - 1));
        reason = `multiplier x${mult}`;
      } else if (kind === "flat_bonus") {
        bonus = Number((c as any).bonusPoints ?? 0);
        reason = `flat bonus ${bonus}`;
      } else if (kind === "per_eur") {
        const ppe = c.bonusPointsPerEur ?? 0;
        bonus = Math.round((subtotal / 100) * ppe);
        reason = `${ppe} pts/eur`;
      } else if (c.multiBuy) {
        const mb = c.multiBuy;
        let eligibleQty = 0;
        for (const line of lines) {
          if (mb.sku && mb.sku !== line.sku) continue;
          if (mb.category && mb.category !== line.category) continue;
          eligibleQty += line.qty;
        }
        if (eligibleQty >= mb.buyQty) {
          const times = Math.floor(eligibleQty / mb.buyQty);
          bonus = times * mb.bonusPoints;
          reason = `multi-buy ${times}x`;
        }
      } else if (c.bonusPointsPerEur > 0) {
        bonus = Math.round((subtotal / 100) * c.bonusPointsPerEur);
        reason = `${c.bonusPointsPerEur} pts/eur`;
      }
      if (bonus > 0) {
        awards.push({ campaignId: c.id, campaignName: c.name, bonusPoints: bonus, reason });
      }
    }
    return awards;
  }
}

function isActive(c: Campaign, at: string, tier: LoyaltyTier): boolean {
  if (!c.active) return false;
  if (c.startsAt && at < c.startsAt) return false;
  if (c.endsAt && at > c.endsAt) return false;
  if (c.minTier && tierRank(tier) < tierRank(c.minTier)) return false;
  return true;
}

function normalizeMultiBuy(mb?: any): MultiBuyReward | undefined {
  if (!mb) return undefined;
  if (!Number.isInteger(mb.buyQty) || mb.buyQty < 1) return undefined;
  if (!Number.isInteger(mb.bonusPoints) || mb.bonusPoints < 0) return undefined;
  return { buyQty: mb.buyQty, bonusPoints: mb.bonusPoints, sku: clean(mb.sku), category: clean(mb.category) };
}

function normalizeMaxAwards(v?: number): number | undefined {
  if (v === undefined) return undefined;
  if (!Number.isInteger(v) || v < 1) return undefined;
  return v;
}

function normalizeDate(value?: string): string | undefined {
  if (value === undefined || value === "") return undefined;
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return undefined;
  return d.toISOString();
}

function clean(value?: string): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  return trimmed.length ? trimmed : undefined;
}
