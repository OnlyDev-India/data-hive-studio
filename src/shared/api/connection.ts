import { invoke } from "@tauri-apps/api/core";
import { WEB, webClose, webConnect } from "./web";
import { dedupe, dispatchDbCall, hinted, serverUnsupported } from "./dispatch";
import { connGuardOf } from "./read-only";
import type {
  ActivityEntry,
  CancelSource,
  CatalogOverview,
  ConnGuard,
  ConnectionInfo,
  FieldShape,
  RoleDetail,
  SchemaObject,
  SchemaGraphResult,
  SchemaObjectKind,
  SchemaApplyReport,
  SchemaOp,
  TableInfo,
  TableSchema,
} from "./types";

/** Open an existing database from raw bytes and register a connection. */
export async function openDatabase(
  name: string,
  bytes: number[],
): Promise<ConnectionInfo> {
  return invoke("open_database", { name, bytes });
}

/** Open an existing database directly from its file path. Changes persist to
 * that file automatically. `guard`: the read only flag and environment label
 * (spec 0007); omitted opens a normal, writable connection. A read only file
 * is opened with the read only flag, so nothing can write to it. */
export async function openDatabasePath(
  path: string,
  guard?: ConnGuard,
  savedId?: string,
): Promise<ConnectionInfo> {
  return invoke("open_database_path", { path, guard, savedId });
}

/** Remember the real file a connection should save to (set after the first
 * time a freshly-created database is exported). Returns the updated
 * connection: an unsaved one's `conn_key` follows the new file (spec 0032
 * AC-11), so put it back in the store with `updateConn`. */
export async function setDatabasePath(
  connId: string,
  path: string,
): Promise<ConnectionInfo> {
  return invoke("set_database_path", { connId, path });
}

/** Create a new, empty database and register a connection. */
export async function createDatabase(name: string): Promise<ConnectionInfo> {
  return invoke("create_database", { name });
}

/** Close a connection and clean up its temp file. On the web this frees the
 *  server's pool for it at once. */
export async function closeConnection(connId: string): Promise<void> {
  if (WEB) return webClose(connId);
  return invoke("close_connection", { connId });
}

/** An SSH tunnel to reach the database through — mirrors
 *  `ssh_tunnel::SshConfig` on the Rust side. */
export interface SshConnectParams {
  host: string;
  port?: number;
  user: string;
  /** "password" | "key" */
  auth_mode: string;
  password?: string;
  key_file?: string;
  key_passphrase?: string;
  host_key_fingerprint?: string;
}

/** List tables and views in the database. */
export interface PgConnectParams extends ConnGuard {
  host: string;
  port: number;
  user: string;
  password: string;
  database: string;
  /** disable | prefer | require | verify-ca | verify-full */
  ssl_mode?: string;
  ssl_ca_file?: string;
  ssl_client_cert_file?: string;
  ssl_client_key_file?: string;
  /** Max pool connections (default 12 when omitted). */
  pool_max?: number;
  /** Min pool connections kept open (default 1 when omitted). */
  pool_min?: number;
  /** How long to wait for a pooled connection before giving up (default 30s). */
  connect_timeout_secs?: number;
  /** How long a pooled connection can sit idle before being closed (default 15 minutes). */
  idle_timeout_secs?: number;
  /** Max lifetime of a pooled connection regardless of activity (default 30 minutes). */
  max_lifetime_secs?: number;
  ssh?: SshConnectParams;
}

/** Connect to a PostgreSQL server (adapter installed in the home sidebar).
 *  `savedId`: the `id` of the saved entry this connect opens, if any. Rust
 *  treats it as a hint only (spec 0030, spec 0032 AC-7): it is kept only
 *  when that entry's target is the one opened, then names the entry and
 *  picks its `conn_key`; it never sets an AI access level. */
export async function connectPostgres(
  params: PgConnectParams,
  savedId?: string,
): Promise<ConnectionInfo> {
  if (WEB) return webOpen("postgres", params);
  return invoke("connect_postgres", { params, savedId });
}

/** Parameters for connecting to a MySQL or MariaDB server (spec 0025). The
 *  same shape as Postgres, with MySQL's own SSL mode names and an optional
 *  database (empty lands on the server). */
export interface MySqlConnectParams extends Omit<PgConnectParams, "database"> {
  database?: string;
  /** DISABLED | PREFERRED | REQUIRED | VERIFY_CA | VERIFY_IDENTITY */
  ssl_mode?: string;
}

/** Connect to a MySQL or MariaDB server. `kind` is the picker entry; the
 *  adapter follows the server it detects (`ConnectionInfo.server`). */
export async function connectMysql(
  params: MySqlConnectParams,
  kind: "mysql" | "mariadb",
  savedId?: string,
): Promise<ConnectionInfo> {
  if (WEB) return webOpen(kind, params);
  return invoke("connect_mysql", { params, kind, savedId });
}

/** Parameters for connecting to a MongoDB server. */
export interface MongoConnectParams extends ConnGuard {
  host: string;
  port: number;
  user: string;
  password: string;
  database: string;
  /** Auth source database (defaults to "admin" when omitted). */
  auth_db?: string;
  srv?: boolean;
  tls?: boolean;
  ssl_ca_file?: string;
  ssl_client_cert_file?: string;
  /** Disable retryable writes (`retryWrites=false`) — required for Amazon DocumentDB. */
  retry_writes?: boolean;
  /** Replica set name — required by a real Amazon DocumentDB cluster (typically "rs0"). */
  replica_set?: string;
  /** Max connections per server in the pool (driver default 10). */
  pool_max?: number;
  /** Min connections per server kept open (driver default 0). */
  pool_min?: number;
  /** TCP connect timeout for each connection (driver default 10s). */
  connect_timeout_secs?: number;
  /** How long a pooled connection can sit idle before being closed (driver default: never). */
  idle_timeout_secs?: number;
  /** How long to keep trying to find a usable server before giving up (driver default 30s). */
  server_selection_timeout_secs?: number;
  ssh?: SshConnectParams;
}

/** Connect to a MongoDB server and register the connection. `savedId`:
 *  the saved entry hint, as for `connectPostgres`. */
export async function connectMongo(
  params: MongoConnectParams,
  savedId?: string,
): Promise<ConnectionInfo> {
  if (WEB) return webOpen("mongodb", params);
  return invoke("connect_mongodb", { params, savedId });
}

/** Web build: send the details to the server once and get a connection back.
 *  The id is the server's handle. The guard fields the form set come along,
 *  but the server's own `DH_READ_ONLY` switch is what really refuses writes. */
async function webOpen(
  kind: "postgres" | "mysql" | "mariadb" | "mongodb",
  params: PgConnectParams | MySqlConnectParams | MongoConnectParams,
): Promise<ConnectionInfo> {
  const { ssh, ...rest } = params;
  const details: Record<string, unknown> = { ...rest, kind };
  if (ssh) {
    details.ssh = { host: ssh.host, port: ssh.port, user: ssh.user };
    details.ssh_password = ssh.password;
  }
  const { id, server, conn_key } = await webConnect(details);
  return {
    id,
    // The target key the server built (spec 0032 AC-14).
    conn_key: conn_key ?? null,
    // A MySQL connection with no database is named `user@host`, as on the
    // desktop app, so it never keys on an empty name.
    name: params.database?.trim() || `${params.user}@${params.host}`,
    kind,
    ...(server ? { server } : {}),
    ...connGuardOf(params),
  };
}

export function listTables(connId: string): Promise<TableInfo[]> {
  return dedupe(`tables:${connId}`, () =>
    dispatchDbCall<TableInfo[]>(connId, {
      httpMethod: "GET",
      httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/tables`,
      localCmd: "list_tables",
      args: { connId },
    }),
  );
}

/** Schemas the user can switch between on this connection (Postgres). */
export async function listSchemas(connId: string): Promise<string[]> {
  return dispatchDbCall<string[]>(connId, {
    httpMethod: "GET",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/schemas`,
    localCmd: "list_schemas",
    args: { connId },
  });
}

/** Schemas + databases + active schema in ONE catalog round trip — the
 *  sidebar bootstrap. */
export async function catalogOverview(
  connId: string,
): Promise<CatalogOverview> {
  return dispatchDbCall<CatalogOverview>(connId, {
    httpMethod: "GET",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/catalog`,
    localCmd: "catalog_overview",
    args: { connId },
  });
}

/** Databases reachable with this connection's server credentials (Postgres). */
export async function listDatabases(connId: string): Promise<string[]> {
  return dispatchDbCall<string[]>(connId, {
    httpMethod: "GET",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/databases`,
    localCmd: "list_databases",
    args: { connId },
  });
}

/** Schemas within `database` (omitted = this connection's own database) —
 *  the sidebar catalog tree's per-database schema list. */
export async function listSchemasIn(
  connId: string,
  database?: string,
): Promise<string[]> {
  return dispatchDbCall<string[]>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/schemas-in`,
    httpBody: { database: database ?? null },
    localCmd: "list_schemas_in",
    args: { connId, database: database ?? null },
  });
}

/** Tables/Views/Materialized Views/Procedures/Functions/Sequences/Types in
 *  one schema of `database` (omitted = this connection's own database) —
 *  the sidebar catalog tree's per-schema category rows. */
export async function listSchemaObjects(
  connId: string,
  schema: string,
  kind: SchemaObjectKind,
  database?: string,
): Promise<SchemaObject[]> {
  return dispatchDbCall<SchemaObject[]>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/schema-objects`,
    httpBody: { database: database ?? null, schema, kind },
    localCmd: "list_schema_objects",
    args: { connId, database: database ?? null, schema, kind },
  });
}

/** The text that creates one view, routine, trigger or event, as the server
 *  writes it (MySQL `SHOW CREATE ...`), for the sidebar's definition tab.
 *  `database` omitted = this connection's own. */
export async function objectDefinition(
  connId: string,
  kind: SchemaObjectKind,
  name: string,
  database?: string,
): Promise<string> {
  return dispatchDbCall<string>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/definition`,
    httpBody: { database: database ?? null, kind, name },
    localCmd: "object_definition",
    args: { connId, database: database ?? null, kind, name },
  });
}

/** Server-wide roles (Postgres) — the sidebar catalog tree's "Users &
 *  Privileges" row. */
export async function listRoles(connId: string): Promise<SchemaObject[]> {
  return dispatchDbCall<SchemaObject[]>(connId, {
    httpMethod: "GET",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/roles`,
    localCmd: "list_roles",
    args: { connId },
  });
}

/** Installed extensions (Postgres `pg_extension`) within `database` (omitted
 *  = this connection's own) — the sidebar catalog tree's "Extensions" row,
 *  shown once per database node. Unlike `listRoles` (cluster-wide, no
 *  database concept at all) extensions ARE per-database, but they're still
 *  not owned by any one schema — so this doesn't take a `schema` param the
 *  way `listSchemaObjects` does. */
export async function listExtensions(
  connId: string,
  database?: string,
): Promise<SchemaObject[]> {
  return dispatchDbCall<SchemaObject[]>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/extensions`,
    httpBody: { database: database ?? null },
    localCmd: "list_extensions",
    args: { connId, database: database ?? null },
  });
}

/** Full attribute set for every role (Postgres) — the Users & Privileges tab. */
export async function listRoleDetails(connId: string): Promise<RoleDetail[]> {
  return dispatchDbCall<RoleDetail[]>(connId, {
    httpMethod: "GET",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/role-details`,
    localCmd: "list_role_details",
    args: { connId },
  });
}

/** Fetch a page of documents from a MongoDB collection. */
export interface ListDocumentsParams {
  filter?: Record<string, unknown>;
  skip?: number;
  limit?: number;
}

export interface MongoDocumentsResult {
  documents: unknown[];
  total: number;
}

export async function listDocuments(
  connId: string,
  collection: string,
  params?: ListDocumentsParams,
): Promise<MongoDocumentsResult> {
  const args = {
    connId,
    collection,
    filter: params?.filter ?? null,
    skip: params?.skip ?? 0,
    limit: params?.limit ?? 50,
  };
  return dispatchDbCall<MongoDocumentsResult>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/mongo/documents`,
    httpBody: {
      collection,
      filter: args.filter,
      skip: args.skip,
      limit: args.limit,
    },
    localCmd: "list_documents",
    args,
  });
}

export interface MongoExtDocumentsResult {
  documents: string[];
  total: number;
}

/** Fetch a page of documents rendered as type-aware MQL extended JSON text
 *  (the JSON editor's data source — types like ObjectId/ISODate survive). */
export async function listDocumentsExt(
  connId: string,
  collection: string,
  params?: ListDocumentsParams,
): Promise<MongoExtDocumentsResult> {
  const args = {
    connId,
    collection,
    filter: params?.filter ?? null,
    skip: params?.skip ?? 0,
    limit: params?.limit ?? 50,
  };
  return dispatchDbCall<MongoExtDocumentsResult>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/mongo/documents/ext`,
    httpBody: {
      collection,
      filter: args.filter,
      skip: args.skip,
      limit: args.limit,
    },
    localCmd: "list_documents_ext",
    args,
  });
}

/** Replace a single MongoDB document (matched by ObjectId hex `_id`) with the
 *  document parsed from `documentText` (MQL extended JSON). */
export async function saveDocument(
  connId: string,
  collection: string,
  id: string,
  documentText: string,
): Promise<boolean> {
  return dispatchDbCall<boolean>(connId, {
    httpMethod: "POST",
    httpPath: (cid) => `/v1/c/${encodeURIComponent(cid)}/mongo/documents/save`,
    httpBody: { collection, id, document_text: documentText },
    localCmd: "save_document",
    args: { connId, collection, id, documentText },
  });
}

/** Insert a new MongoDB document parsed from `documentText` (MQL extended JSON). */
export async function insertDocument(
  connId: string,
  collection: string,
  documentText: string,
): Promise<void> {
  return dispatchDbCall<void>(connId, {
    httpMethod: "POST",
    httpPath: (cid) =>
      `/v1/c/${encodeURIComponent(cid)}/mongo/documents/insert`,
    httpBody: { collection, document_text: documentText },
    localCmd: "insert_document",
    args: { connId, collection, documentText },
  });
}

export interface MongoRunResult {
  command: string;
  columns: string[];
  rows: (string | null)[][];
  documents: unknown[];
  rows_affected: number;
  is_select: boolean;
  message: string | null;
  error: string | null;
  /** Set by `use <db>` so the console updates its current-database context. */
  switch_db: string | null;
  elapsed_ms: number;
  /** The user stopped this run (spec 0006). Not an error. Documents a
   *  stopped write already changed stay changed. Absent from an older
   *  server's reply. */
  cancelled?: boolean;
  /** Who stopped it, when not the run's own Stop (spec 0025). */
  cancel_source?: CancelSource;
  /** A streamed result: how many entries of `rows` are valid (see
   *  `QueryResult.row_count`). Absent means all of them. */
  row_count?: number;
}

/** Run a MongoDB console command (JSON find/aggregate or a shell-subset
 *  statement) against `database`. `collection` is the console's current
 *  collection, used only for bare JSON query/pipeline input. `runId` makes
 *  the run stoppable through `cancelRun`; a stopped run resolves with
 *  `cancelled: true`. Only desktop local connections honor it so far, see
 *  `canCancelRun`. */
export async function runMongo(
  connId: string,
  database: string,
  collection: string | null,
  script: string,
  runId?: string,
): Promise<MongoRunResult> {
  return dispatchDbCall<MongoRunResult>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/mongo/run`,
    httpBody: { database, collection, script },
    localCmd: "run_mongo",
    args: { connId, database, collection, script, runId },
  });
}

/** Point every unqualified operation at `schema` (Postgres). */
export async function setActiveSchema(
  connId: string,
  schema: string,
): Promise<void> {
  return dispatchDbCall<void>(connId, {
    httpMethod: "PUT",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/active-schema`,
    httpBody: { schema },
    localCmd: "set_active_schema",
    args: { connId, schema },
  });
}

/** Close ONE sibling database's own connection right now (Postgres) — the
 *  sidebar's per-database "Disconnect", distinct from disconnecting the
 *  whole connection. */
export async function disconnectDatabase(
  connId: string,
  database: string,
): Promise<void> {
  return dispatchDbCall<void>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/disconnect-database`,
    httpBody: { database },
    localCmd: "disconnect_database",
    args: { connId, database },
  });
}

/** Create a database on the same server (Postgres, MySQL). `charset` and
 *  `collation` are MySQL's options; other engines refuse them. */
export async function createPgDatabase(
  connId: string,
  name: string,
  options?: { charset?: string; collation?: string },
): Promise<void> {
  serverUnsupported();
  return hinted(
    invoke("create_pg_database", {
      connId,
      name,
      charset: options?.charset || null,
      collation: options?.collation || null,
    }),
  );
}

/** Drop a database on the same server (Postgres). */
export async function dropPgDatabase(
  connId: string,
  name: string,
): Promise<void> {
  serverUnsupported();
  return hinted(invoke("drop_pg_database", { connId, name }));
}

/** Create a schema (Postgres). `database`: omitted = this connection's own. */
export async function createPgSchema(
  connId: string,
  name: string,
  database?: string,
): Promise<void> {
  serverUnsupported();
  return hinted(
    invoke("create_pg_schema", { connId, name, database: database ?? null }),
  );
}

/** Create a collection in the active database (MongoDB). */
/** `database`: omitted = this connection's own primary database — set to
 *  target a sibling database's catalog tree row (see the sidebar's
 *  multi-database browsing). */
export async function createMongoCollection(
  connId: string,
  name: string,
  database?: string,
): Promise<void> {
  return dispatchDbCall<void>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/mongo/collections`,
    httpBody: { name, database: database ?? null },
    localCmd: "create_mongo_collection",
    args: { connId, database: database ?? null, name },
  });
}

/** Drop a schema; `cascade` also drops every object inside it (Postgres). */
export async function dropPgSchema(
  connId: string,
  name: string,
  cascade: boolean,
): Promise<void> {
  serverUnsupported();
  return hinted(invoke("drop_pg_schema", { connId, name, cascade }));
}

/** Refresh a materialized view (Postgres). `database`/`schema`: omitted =
 *  this connection's own primary database/active schema. */
export async function refreshMatview(
  connId: string,
  name: string,
  database?: string,
  schema?: string,
): Promise<void> {
  serverUnsupported();
  return hinted(invoke("refresh_matview", { connId, database, schema, name }));
}

/** The schema unqualified operations currently target (Postgres). */
export async function getActiveSchema(connId: string): Promise<string> {
  return dispatchDbCall<string>(connId, {
    httpMethod: "GET",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/active-schema`,
    localCmd: "active_schema",
    args: { connId },
  });
}

/** Fetch the schema (columns, FKs, indexes) for a table. Concurrent calls
 *  for the same (database, schema, table) share one round trip (StrictMode
 *  / multi-tab effects). Never the SQL/Mongo editor, so the backend always
 *  logs this as an app-initiated activity entry — see
 *  `crate::db::table_schema`. `database`/`schema` (both omitted = this
 *  connection's own primary database/active schema) target a table opened
 *  from a database/schema other than the connection's own — see
 *  `open_object` in the sidebar catalog tree. */
export function tableSchema(
  connId: string,
  table: string,
  database?: string,
  schema?: string,
): Promise<TableSchema> {
  return dedupe(
    `schema:${connId} ${database ?? ""} ${schema ?? ""} ${table}`,
    () =>
      dispatchDbCall<TableSchema>(connId, {
        httpMethod: "GET",
        httpPath: (id) => {
          const query = new URLSearchParams();
          if (database) query.set("database", database);
          if (schema) query.set("schema", schema);
          const qs = query.toString();
          return `/v1/c/${encodeURIComponent(id)}/schema/${encodeURIComponent(table)}${qs ? `?${qs}` : ""}`;
        },
        localCmd: "table_schema",
        args: {
          connId,
          database: database ?? null,
          schema: schema ?? null,
          table,
        },
      }),
  );
}

/** Every table of one schema with its foreign keys, for the relation diagram.
 *  `database`/`schema` as in `tableSchema`. */
export function schemaGraph(
  connId: string,
  database?: string,
  schema?: string,
): Promise<SchemaGraphResult> {
  return dedupe(
    `schema-graph:${connId} ${database ?? ""} ${schema ?? ""}`,
    () =>
      dispatchDbCall<SchemaGraphResult>(connId, {
        httpMethod: "GET",
        httpPath: (id) => {
          const query = new URLSearchParams();
          if (database) query.set("database", database);
          if (schema) query.set("schema", schema);
          const qs = query.toString();
          return `/v1/c/${encodeURIComponent(id)}/schema-graph${qs ? `?${qs}` : ""}`;
        },
        localCmd: "schema_graph",
        args: { connId, database: database ?? null, schema: schema ?? null },
      }),
  );
}

/** The recursively inferred nested field shape for a MongoDB collection
 *  (spec 0001's "Fields" view) — independent of `tableSchema`/`ColumnInfo`,
 *  so the data grid's column headers are never affected by this call.
 *  `database` is required, matching `MongoSchemaEditor`'s own convention
 *  (Mongo tabs always carry one explicitly). Deduped the same way as
 *  `tableSchema`, since this is an idempotent introspection read too. */
export function mongoFieldTree(
  connId: string,
  database: string,
  collection: string,
): Promise<FieldShape[]> {
  return dedupe(`field-tree:${connId} ${database} ${collection}`, () =>
    dispatchDbCall<FieldShape[]>(connId, {
      httpMethod: "GET",
      httpPath: (id) =>
        `/v1/c/${encodeURIComponent(id)}/mongo/field-tree/${encodeURIComponent(collection)}?database=${encodeURIComponent(database)}`,
      localCmd: "mongo_field_tree",
      args: { connId, database, collection },
    }),
  );
}

/** Newest-first snapshot of executed backend commands (panel hydration). */
export async function getActivity(limit = 200): Promise<ActivityEntry[]> {
  if (WEB) return [];
  return invoke("get_activity", { limit });
}

/** Wipe the backend activity log. Pass `connKey` (preferred — a stable
 *  identity, matches entries across reconnects) or `connId` (the running
 *  session's id, for entries logged before `conn_key` existed) to scope the
 *  clear to one connection's history instead of wiping every connection's. */
export async function clearActivity(
  connKey?: string,
  connId?: string,
): Promise<void> {
  if (WEB) return;
  return invoke("clear_activity", { connKey, connId });
}

/** Tell the backend whether to store the app's own background entries. */
export async function setSaveAppActivity(enabled: boolean): Promise<void> {
  if (WEB) return;
  return invoke("set_save_app_activity", { enabled });
}

/** Apply staged schema (DDL) ops in order and report every statement and
 *  how it ended. On MySQL a failure stops the batch partway and comes back
 *  in the report (spec 0025 AC-19); elsewhere it throws and nothing landed.
 *  `database`/`schema`: omitted = this connection's own primary
 *  database/active schema. */
export async function applySchemaOpsReport(
  connId: string,
  ops: SchemaOp[],
  database?: string,
  schema?: string,
): Promise<SchemaApplyReport> {
  return dispatchDbCall<SchemaApplyReport>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/schema-ops`,
    httpBody: { ops, database: database ?? null, schema: schema ?? null },
    localCmd: "apply_schema_ops",
    args: { connId, database: database ?? null, schema: schema ?? null, ops },
  });
}

/** Apply staged schema (DDL) ops in order; returns every statement that ran
 * (for display/copy). Throws on the first failing op, naming how many
 * statements before it already landed when the engine can't undo them. */
export async function applySchemaOps(
  connId: string,
  ops: SchemaOp[],
  database?: string,
  schema?: string,
): Promise<string[]> {
  const report = await applySchemaOpsReport(connId, ops, database, schema);
  const applied = report.statements
    .filter((s) => s.status === "applied")
    .map((s) => s.sql);
  const failed = report.statements.find((s) => s.status === "failed");
  if (failed) {
    throw new Error(
      applied.length > 0
        ? `${failed.message ?? "Failed"} (${applied.length} statement${applied.length === 1 ? "" : "s"} before it stay applied)`
        : (failed.message ?? "Failed"),
    );
  }
  return applied;
}

/** The exact statements `applySchemaOps` would run (MySQL), for the review
 *  dialog. Runs only catalog reads. Throws on engines that build their DDL
 *  as they go. */
export async function planSchemaOps(
  connId: string,
  ops: SchemaOp[],
  database?: string,
  schema?: string,
): Promise<string[]> {
  return dispatchDbCall<string[]>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/schema-ops/plan`,
    httpBody: { ops, database: database ?? null, schema: schema ?? null },
    localCmd: "plan_schema_ops",
    args: { connId, database: database ?? null, schema: schema ?? null, ops },
  });
}

/** Serialize the database back to bytes for save. */
export async function saveDatabase(connId: string): Promise<number[]> {
  serverUnsupported();

  return invoke("save_database", { connId });
}

/** Duplicate a table/collection under a new name, including structure and
 *  indexes. `copyData` controls whether the data comes along too — honored
 *  by MongoDB (the sidebar's "Duplicate collection" checkbox); SQL adapters
 *  always copy everything regardless, for now. Returns the statements that
 *  ran. `database`/`schema`: omitted = this connection's own primary
 *  database/active schema. */
export async function duplicateTable(
  connId: string,
  source: string,
  target: string,
  copyData = true,
  database?: string,
  schema?: string,
): Promise<string[]> {
  return dispatchDbCall<string[]>(connId, {
    httpMethod: "POST",
    httpPath: (id) => `/v1/c/${encodeURIComponent(id)}/duplicate`,
    httpBody: {
      source,
      target,
      copy_data: copyData,
      database: database ?? null,
      schema: schema ?? null,
    },
    localCmd: "duplicate_table",
    args: {
      connId,
      database: database ?? null,
      schema: schema ?? null,
      source,
      target,
      copyData,
    },
  });
}

/** Read a file from disk as raw bytes (opened via the native dialog). */
export async function readFile(path: string): Promise<number[]> {
  return invoke("read_file", { path });
}

/** Write raw bytes to a file (chosen via the native save dialog). */
export async function writeFile(path: string, bytes: number[]): Promise<void> {
  return invoke("write_file", { path, bytes });
}
