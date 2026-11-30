import type { Role } from "../http/context";
import type { Platform } from "../platform/platform";
import { DomainError } from "../util/result";

export interface FeatureFlag {
  key: string;
  enabled: boolean;
  /** Percentage of subjects (0-100) that see the flag; 100 when absent. */
  rollout?: number;
  /** When non-empty, only these roles see the flag. */
  roles?: Role[];
  updatedAt?: string;
}

export interface FlagSubject {
  id?: string;
  role?: Role;
}

/** 32-bit FNV-1a; stable across processes, so rollout buckets do not move between restarts. */
export function fnv1a(input: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < input.length; i++) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** Bucket 0-99 of a subject for one flag (salted with the key so flags roll out independently). */
export const rolloutBucket = (key: string, subjectId: string): number => fnv1a(`${key}:${subjectId}`) % 100;

export const DEFAULT_FLAGS: FeatureFlag[] = [
  { key: "reviews", enabled: false },
  { key: "promo_banner", enabled: true },
  { key: "express_shipping", enabled: true },
  { key: "recommendations", enabled: true },
];

export class FlagService {
  private flags = new Map<string, FeatureFlag>();

  constructor(private readonly p: Platform, defaults: FeatureFlag[] = DEFAULT_FLAGS) {
    for (const f of defaults) this.flags.set(f.key, { ...f });
  }

  list(): FeatureFlag[] {
    return [...this.flags.values()].sort((a, b) => a.key.localeCompare(b.key));
  }

  get(key: string): FeatureFlag {
    const f = this.flags.get(key);
    if (!f) throw DomainError.notFound("flag", key);
    return f;
  }

  /** Creates or replaces a flag and publishes `flag.changed`. */
  set(key: string, input: Omit<FeatureFlag, "key" | "updatedAt">, actor: string): FeatureFlag {
    if (!/^[a-z][a-z0-9_]{1,47}$/.test(key)) throw DomainError.invalid("flag key must be snake_case (2-48 characters)");
    const at = this.p.clock.now().toISOString();
    const flag: FeatureFlag = { key, ...input, updatedAt: at };
    this.flags.set(key, flag);
    this.p.bus.emit("flag.changed", { key, enabled: flag.enabled, actor, at });
    return flag;
  }

  isEnabled(key: string, subject: FlagSubject = {}): boolean {
    const f = this.flags.get(key);
    if (!f?.enabled) return false;
    if (f.roles?.length && (!subject.role || !f.roles.includes(subject.role))) return false;
    const rollout = f.rollout ?? 100;
    if (rollout >= 100) return true;
    if (rollout <= 0 || !subject.id) return false;
    return rolloutBucket(key, subject.id) < rollout;
  }

  evaluateAll(subject: FlagSubject = {}): Record<string, boolean> {
    return Object.fromEntries(this.list().map((f) => [f.key, this.isEnabled(f.key, subject)]));
  }
}
