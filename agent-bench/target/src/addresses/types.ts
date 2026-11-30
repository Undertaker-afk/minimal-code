export type ZoneId = "domestic" | "eu1" | "eu2" | "non_eu";

export interface Country {
  code: string;
  name: string;
  zone: ZoneId;
}

export interface AddressInput {
  name: string;
  line1: string;
  line2?: string;
  city: string;
  postalCode: string;
  country: string;
  isDefault?: boolean;
}

export interface NormalizedAddress extends AddressInput {
  fingerprint: string;
  normalizedAt: string;
}