import type { ConnectionInfo } from "@/shared/api";
import type { SavedConnParams } from "@/shared/store";

// Finds the saved connection behind an open one, for the connection form
// (spec 0007). It does not drive AI access levels: Rust resolves those from
// the target it recorded at connect (spec 0030).

function sameKind(conn: ConnectionInfo, saved: SavedConnParams): boolean {
  // A DocumentDB profile connects as MongoDB.
  const saved_kind = saved.kind === "documentdb" ? "mongodb" : saved.kind;
  return (saved_kind ?? "postgres") === conn.kind;
}

/** The name of the saved connection an open one came from, or null. The link
 *  is the display name the connect form recorded with the live connection's
 *  parameters; when that is missing (a connection opened without a name), it
 *  falls back to the same server, user and database, or for SQLite the same
 *  file. */
export function savedNameFor(
  conn: ConnectionInfo,
  recent: SavedConnParams | undefined,
  saved_local: Record<string, SavedConnParams>,
): string | null {
  if (
    recent?.name &&
    saved_local[recent.name] &&
    sameKind(conn, saved_local[recent.name])
  ) {
    return recent.name;
  }
  for (const [name, saved] of Object.entries(saved_local)) {
    if (!sameKind(conn, saved)) continue;
    if (conn.kind === "sqlite") {
      if (conn.source_path && saved.source_path === conn.source_path)
        return name;
      continue;
    }
    if (
      recent &&
      saved.host === recent.host &&
      saved.port === recent.port &&
      saved.user === recent.user &&
      saved.database === recent.database
    ) {
      return name;
    }
  }
  return null;
}
