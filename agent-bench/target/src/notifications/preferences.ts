export interface NotificationPreferences {
  orderUpdates: boolean;
  marketing: boolean;
  sms: boolean;
}

export const defaultPreferences: NotificationPreferences = { orderUpdates: true, marketing: false, sms: false };

/** Per-email notification preferences; unknown emails get the defaults. */
export class PreferenceStore {
  private prefs = new Map<string, NotificationPreferences>();

  get(email: string): NotificationPreferences {
    return { ...(this.prefs.get(email.toLowerCase()) ?? defaultPreferences) };
  }

  set(email: string, patch: Partial<NotificationPreferences>): NotificationPreferences {
    const next = { ...this.get(email), ...patch };
    this.prefs.set(email.toLowerCase(), next);
    return { ...next };
  }

  delete(email: string): void {
    this.prefs.delete(email.toLowerCase());
  }
}
