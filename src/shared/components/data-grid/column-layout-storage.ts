/** Persisted column layout for one table/collection — drag-reorder, widths,
 *  pinned/hidden sets, and sort — scoped by the connection's `conn_key` plus
 *  database, schema and table (spec 0032 AC-5), so it survives a reconnect
 *  and the same table name elsewhere never shares a layout.
 *  Mirrors dbx's `dataGridColumnLayoutStorage.ts` shape (versioned, one
 *  localStorage entry per table) rather than a single blob for every table,
 *  so evicting/inspecting one table's layout doesn't touch any other's.
 *
 *  Deliberately NOT included here: filters/custom_where. Those are owned by
 *  the pane (`table-pane.tsx`/`mongo-collection-pane.tsx`), not this grid's
 *  own controller — persisting them means those panes reading/writing this
 *  same storage key too, which is a bigger, separate change. Add it if
 *  losing filters on tab-close turns out to matter in practice. */

import type { SortKey } from "./types";

export interface ColumnLayout {
  version: 1;
  /** Full column-name permutation from drag-reorder; `null` = natural
   *  (unreordered) DB order. */
  column_order: string[] | null;
  col_widths: Record<string, number>;
  pinned: string[];
  hidden: string[];
  /** Sort keys in priority order; empty = unsorted. */
  sort_keys: SortKey[];
}

/** Pre-multi-sort shape a layout saved before this field existed may still
 *  have on disk — normalized into `sort_keys` on load so upgrading doesn't
 *  silently drop a user's existing saved sort. */
interface LegacySortShape {
  sort_col?: string | null;
  sort_asc?: boolean;
}

const STORAGE_PREFIX = "dh-studio:grid-layout:";
/** Keys filed by `conn_key` start with this; older ones were filed by the
 *  throwaway session id and could never be read back. */
const V2 = "v2:";

/** The key a table's layout is filed under, or null for a connection with
 *  no `conn_key` (its layouts last for the life of the grid only). */
export function columnLayoutKey(
  conn_key: string | null | undefined,
  database: string | null | undefined,
  schema: string | null | undefined,
  table: string,
): string | null {
  if (!conn_key) return null;
  return `${V2}${conn_key}::${database ?? ""}::${schema ?? ""}::${table}`;
}

/** Every stored layout key (without the storage prefix) starting with
 *  `prefix`, removed: a deleted saved entry passes `v2:saved:<id>::`. */
export function removeColumnLayouts(prefix: string): void {
  try {
    const doomed: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k?.startsWith(STORAGE_PREFIX + prefix)) doomed.push(k);
    }
    for (const k of doomed) localStorage.removeItem(k);
  } catch {
    // Storage unavailable: nothing to remove.
  }
}

/** One time sweep at startup (spec 0032 AC-8): layouts filed by the old
 *  session id key are unreachable, so they are deleted. `v2` ones stay. */
export function sweepLegacyColumnLayouts(): void {
  try {
    const doomed: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i);
      if (k?.startsWith(STORAGE_PREFIX) && !k.startsWith(STORAGE_PREFIX + V2))
        doomed.push(k);
    }
    for (const k of doomed) localStorage.removeItem(k);
  } catch {
    // Storage unavailable: nothing to sweep.
  }
}

/** `undefined`/`null` key (e.g. a one-off query result with no stable table
 *  identity) means "don't persist" — every function here is a no-op then. */
export function loadColumnLayout(
  key: string | null | undefined,
): ColumnLayout | null {
  if (!key) return null;
  try {
    const raw = localStorage.getItem(STORAGE_PREFIX + key);
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    if (
      !parsed ||
      typeof parsed !== "object" ||
      (parsed as { version?: unknown }).version !== 1
    ) {
      return null;
    }
    const obj = parsed as Partial<ColumnLayout> & LegacySortShape;
    if (!obj.sort_keys) {
      obj.sort_keys = obj.sort_col
        ? [{ column: obj.sort_col, asc: obj.sort_asc ?? true }]
        : [];
    }
    return obj as ColumnLayout;
  } catch {
    return null;
  }
}

export function saveColumnLayout(
  key: string | null | undefined,
  layout: ColumnLayout,
): void {
  if (!key) return;
  try {
    localStorage.setItem(STORAGE_PREFIX + key, JSON.stringify(layout));
  } catch {
    // Storage full/unavailable/private-mode — losing layout persistence
    // isn't worth surfacing an error over.
  }
}
