import type { EntityKind, SyncCursor, SyncDirection } from "./types";

function cursorKey(connectorId: string, entity: EntityKind, direction: SyncDirection): string {
  return `${connectorId}\u0000${entity}\u0000${direction}`;
}

export class CursorStore {
  private readonly cursors = new Map<string, SyncCursor>();

  get(connectorId: string, entity: EntityKind, direction: SyncDirection): SyncCursor | undefined {
    return this.cursors.get(cursorKey(connectorId, entity, direction));
  }

  set(cursor: SyncCursor): void {
    this.cursors.set(cursorKey(cursor.connectorId, cursor.entity, cursor.direction), cursor);
  }

  list(connectorId?: string): SyncCursor[] {
    const all = [...this.cursors.values()];
    return connectorId ? all.filter((c) => c.connectorId === connectorId) : all;
  }

  delete(connectorId: string, entity: EntityKind, direction: SyncDirection): boolean {
    return this.cursors.delete(cursorKey(connectorId, entity, direction));
  }
}
