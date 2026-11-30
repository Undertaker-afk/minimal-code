import { DomainError } from "../util/result";

export interface PasswordHasher {
  hash(password: string): Promise<string>;
  verify(password: string, hash: string): Promise<boolean>;
}

export const MIN_PASSWORD_LENGTH = 8;
export const MAX_PASSWORD_LENGTH = 128;

/** Production hasher: argon2id with OWASP-recommended parameters (19 MiB, 2 iterations). */
export const argon2Hasher: PasswordHasher = {
  hash: (pw) => Bun.password.hash(pw, { algorithm: "argon2id", memoryCost: 19_456, timeCost: 2 }),
  verify: (pw, hash) => Bun.password.verify(pw, hash),
};

/** Deliberately cheap bcrypt for tests and seeding; never use for real accounts. */
export const cheapHasher: PasswordHasher = {
  hash: (pw) => Bun.password.hash(pw, { algorithm: "bcrypt", cost: 4 }),
  verify: (pw, hash) => Bun.password.verify(pw, hash),
};

/** `bun test` sets NODE_ENV=test; everything else gets the real cost. */
export function defaultHasher(): PasswordHasher {
  return process.env.NODE_ENV === "test" ? cheapHasher : argon2Hasher;
}

export function assertPasswordPolicy(password: string, email?: string): void {
  const problem =
    password.length < MIN_PASSWORD_LENGTH ? `must have at least ${MIN_PASSWORD_LENGTH} characters`
    : password.length > MAX_PASSWORD_LENGTH ? `must have at most ${MAX_PASSWORD_LENGTH} characters`
    : /^(.)\1*$/.test(password) ? "must not repeat a single character"
    : email && password.toLowerCase() === email.toLowerCase() ? "must not equal the email address"
    : undefined;
  if (problem) throw DomainError.invalid(`password ${problem}`, [{ path: "password", message: problem }]);
}
