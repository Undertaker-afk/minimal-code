import { isApiError, type ApiClient } from "../core/api";
import { readJson, writeJson, type KeyValueStorage } from "../core/storage";
import { createStore, type Store } from "../core/store";
import type { User } from "../types";

export interface SessionState {
  token?: string;
  user?: User;
}

const KEY = "shopkeep.session.v1";

/** Auth session persisted in localStorage. The api client reads the token lazily. */
export class Session {
  private readonly store: Store<SessionState>;
  private api?: ApiClient;

  constructor(private readonly storage: KeyValueStorage) {
    this.store = createStore(readJson<SessionState>(storage, KEY, {}));
  }

  attach(api: ApiClient): void {
    this.api = api;
  }

  get user(): User | undefined {
    return this.store.get().user;
  }

  token(): string | undefined {
    return this.store.get().token;
  }

  isStaff(): boolean {
    const role = this.user?.role;
    return role === "staff" || role === "admin";
  }

  subscribe(listener: (s: SessionState) => void): () => void {
    return this.store.subscribe(listener);
  }

  async login(email: string, password: string): Promise<User> {
    return this.accept(await this.requireApi().post<{ token: string; user: User }>("/api/auth/login", { email, password }));
  }

  async register(name: string, email: string, password: string): Promise<User> {
    return this.accept(await this.requireApi().post<{ token: string; user: User }>("/api/auth/register", { name, email, password }));
  }

  async logout(): Promise<void> {
    await this.requireApi().post("/api/auth/logout").catch(() => undefined);
    this.set({});
  }

  /** Revalidates a stored token; an expired session signs the user out quietly. */
  async refresh(): Promise<void> {
    if (!this.token()) return;
    try {
      const { user } = await this.requireApi().get<{ user: User }>("/api/auth/me");
      this.set({ token: this.token(), user });
    } catch (err) {
      if (isApiError(err, 401)) this.set({});
    }
  }

  /** Called after the account is deleted server-side. */
  forget(): void {
    this.set({});
  }

  updateName(name: string): void {
    const s = this.store.get();
    if (s.user) this.set({ ...s, user: { ...s.user, name } });
  }

  private accept(res: { token: string; user: User }): User {
    this.set({ token: res.token, user: res.user });
    return res.user;
  }

  private set(state: SessionState): void {
    this.store.set(state);
    writeJson(this.storage, KEY, state);
  }

  private requireApi(): ApiClient {
    if (!this.api) throw new Error("session not attached to an api client");
    return this.api;
  }
}
