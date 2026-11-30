import type { EntityKind, MappingProfile } from "./types";
import { DomainError } from "../util/result";

/** Apply a mapping profile to convert a remote record into a local-shaped record. */
export function mapInbound(
  record: Record<string, unknown>,
  profile: MappingProfile,
): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [remote, local] of Object.entries(profile.fields)) {
    if (profile.ignoredFields.includes(remote)) continue;
    if (remote in record) out[local] = record[remote];
  }
  return out;
}

/** Apply a mapping profile in reverse: local record -> remote-shaped record. */
export function mapOutbound(
  record: Record<string, unknown>,
  profile: MappingProfile,
): Record<string, unknown> {
  const reverse: Record<string, string> = {};
  for (const [remote, local] of Object.entries(profile.fields)) reverse[local] = remote;
  const out: Record<string, unknown> = {};
  for (const [local, value] of Object.entries(record)) {
    const remote = reverse[local];
    if (!remote) continue;
    if (profile.ignoredFields.includes(remote)) continue;
    out[remote] = value;
  }
  return out;
}

/** Extract the composite key value for a record given key fields. */
export function extractKey(
  record: Record<string, unknown>,
  keyFields: readonly string[],
): string {
  if (keyFields.length === 0) {
    throw new DomainError("invalid", "mapping profile has no key fields");
  }
  const parts = keyFields.map((f) => {
    const v = record[f];
    if (v === undefined || v === null || v === "") {
      throw new DomainError("invalid", `missing key field: ${f}`, [
        { path: f, message: "required key field" },
      ]);
    }
    return String(v);
  });
  return parts.join("\u0000");
}

export function profileFor(
  profiles: readonly MappingProfile[],
  entity: EntityKind,
): MappingProfile | undefined {
  return profiles.find((p) => p.entity === entity);
}
