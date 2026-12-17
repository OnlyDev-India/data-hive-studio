# DH Studio architecture

DH Studio is a database client built with **Tauri 2, React 19 and TypeScript** on the front, and **Rust** behind it. It ships two ways:

- **Desktop app** (`src-tauri`): the main product. The React UI calls Rust through Tauri commands.
- **Team server** (`crates/dh-server`): an optional Axum server plus the same React UI built for the browser. It has no accounts and no database of its own. The browser keeps its saved connections and sends them to `POST /v1/connect`; the server only holds the live pools in memory (spec 0010).

Both hosts run the same database code from the shared `dh-core` crate.

Counts below match the code as of version 0.5.9 (December 2026). When you add an engine, a command or a route, update this file in the same change.

---

## 1. Engines

Four Rust adapters, one per wire protocol, sit behind six entries in the connection picker.

| Picker entry | `DbKind` | Rust adapter (`crates/dh-core/src/db/`) | Frontend adapter (`src/shared/api/adapters/`) |
| --- | --- | --- | --- |
| SQLite | `sqlite` | `sqlite/` | `sqlite.ts` |
| PostgreSQL | `postgres` | `postgres/` | `postgres.ts` |
| MySQL | `mysql` | `mysql/` | `mysql.ts` |
| MariaDB | `mariadb` | `mysql/` (the adapter branches on the server it detects) | `mysql.ts` |
| MongoDB | `mongodb` | `mongodb/` | `mongodb.ts` |
| Amazon DocumentDB | `documentdb` | `mongodb/` (same wire protocol) | `mongodb.ts` |

Notes:

- The engine list lives in `DbKind` (`crates/dh-core/src/api/common/connection.rs`). MariaDB and DocumentDB are kept as their own kinds only so a saved connection remembers its picker entry and icon.
- SQLite is desktop only. The web build's saved connections (`src/shared/api/web-connections.ts`) accept `postgres`, `mysql`, `mariadb` and `mongodb`.
- The live server monitor works on PostgreSQL and MongoDB only. Every other adapter returns the default "not available" answer from the `DbAdapter` trait (`crates/dh-core/src/db/adapter.rs`).
- SSH tunnels (`crates/dh-core/src/ssh_tunnel.rs`) run wherever the connection is opened: the desktop app, or the team server.

---

## 2. Crates and hosts

The Cargo workspace (`Cargo.toml`) has three members.

| Crate | Path | Job |
| --- | --- | --- |
| `dh-core` | `crates/dh-core` | Everything that talks to a database: the `DbAdapter` trait and the four adapters, the connection registry, streaming, Explain, table compare, import, the Mongo pipeline and JSON parser, the SQL builder preview, the server monitor, and the activity log. Knows nothing about Tauri or HTTP. |
| `dh-studio` | `src-tauri` | The desktop shell: Tauri commands, the saved connection files, the encrypted secret store, workspace restore, the saved queries library, the updater, the native menu, and the AI assistant. |
| `dh-server` | `crates/dh-server` | The team server: HTTP routes over `dh-core`, the Host, Origin and access key guards, and an in memory handle registry with a cap and an idle timeout. |

```mermaid
flowchart TB
    subgraph UI["React UI · src/"]
        SHELL["app/studio<br/>shell, tab router"]
        FEAT["features/<br/>19 feature folders"]
        SHARED["shared/<br/>api, store, data grid, theme"]
        SHELL --> FEAT --> SHARED
    end

    subgraph Desktop["Desktop app · src-tauri (crate dh-studio)"]
        CMDS["112 Tauri commands<br/>registered in lib.rs"]
        LOCAL["saved connections, secret store,<br/>workspace state, library, activity file"]
        AI["ai/<br/>chat, providers, agents, MCP server"]
    end

    subgraph Server["Team server · crates/dh-server"]
        ROUTES["49 HTTP routes<br/>routes/mod.rs"]
        GUARD["guards: Host, Origin,<br/>optional access key"]
    end

    subgraph Core["crates/dh-core"]
        REG["db registry<br/>conn id to adapter"]
        TRAIT["DbAdapter trait"]
        SQ["sqlite/"]
        PG["postgres/"]
        MY["mysql/<br/>MySQL and MariaDB"]
        MG["mongodb/<br/>MongoDB and DocumentDB"]
        ACT["activity<br/>ring buffer of 500"]
    end

    DBS[("SQLite files, PostgreSQL,<br/>MySQL, MariaDB, MongoDB, DocumentDB")]

    SHARED ==>|"desktop: invoke() and Channel"| CMDS
    SHARED ==>|"web: fetch() and NDJSON"| GUARD --> ROUTES
    CMDS --> LOCAL
    CMDS --> AI
    CMDS --> REG
    ROUTES --> REG
    REG --> TRAIT --> SQ & PG & MY & MG
    SQ & PG & MY & MG --> DBS
    REG --> ACT
    ACT -.->|"activity://entry events (desktop)"| SHARED
```

---

## 3. How the UI reaches Rust

`src/shared/api/` hides the two hosts from the features. `WEB` (`src/shared/api/web.ts`) is true when the page is not running inside Tauri. `dispatchDbCall` (`src/shared/api/dispatch.ts`) then picks one of two paths for each call:

- **Desktop**: `invoke("<command>", args)` into `src-tauri`. Streamed results come back over a Tauri `Channel` (`src/shared/api/streaming.ts`).
- **Web**: an HTTP call to `/v1/...` on `dh-server`, with the access key as a bearer token when one is set. Streamed results come back as NDJSON (`src/shared/api/ndjson.ts`).

Calls that need a local file or the native shell throw "This operation requires the desktop app." on the web (`serverUnsupported`).

### Desktop commands: 112

Counted from `tauri::generate_handler!` in `src-tauri/src/lib.rs`. One of them (`app_menu::set_menu_context`) is compiled on macOS only, so Windows and Linux builds register 111.

| Module | Commands | What they cover |
| --- | --- | --- |
| `commands/` (non AI) | 70 | connect and close, catalog and browse, documents, queries and streams, cancel, compare, Mongo pipeline, SQL builder preview, Explain, monitor, import, schema ops, file read and write, windows |
| `commands/` (AI, `ai_*`) | 24 | assistant settings, keys, model access, chat sessions, history, queue, app actions |
| `local_connections` | 6 | saved connection profiles |
| `workspace_state` | 3 | load, save and clear the restored workspace |
| `updater` | 2 | download, install and restart |
| `library_store` | 2 | saved queries and snippets |
| `lib.rs` | 2 | toggle devtools, quit |
| `secret_store` | 1 | the one time secret store notice |
| `file_open` | 1 | a file the OS asked the app to open |
| `app_menu` | 1 | native menu context (macOS only) |

Quick recount: `sed -n '/generate_handler!\[/,/\])/p' src-tauri/src/lib.rs | grep -cE '^\s+[a-z_:]+,$'`

### Team server routes: 49

All declared in `crates/dh-server/src/routes/mod.rs` (recount with `grep -c '\.route(' crates/dh-server/src/routes/mod.rs`). Most live under `/v1/c/{handle}/...`, where the handle is the live connection the server gave back from `/v1/connect`. The Mongo pipeline helpers (`/v1/mongo/pipeline/...`) need no connection. `/v1/info` is the only route open without the access key.

The server reads its settings from the environment: `DH_BIND`, `PORT`, `DH_STATIC_DIR`, `DH_PUBLIC_URL`, `DH_READ_ONLY`, `DH_ACCESS_KEY` (see `crates/dh-server/src/main.rs`). `docker-compose.yml` runs it behind an nginx container (`Dockerfile.web`, `deploy/nginx.conf`) that serves the web build and proxies `/v1`.

Not on the web: the AI assistant, the saved queries library file, workspace restore, the updater, and SQLite.

---

## 4. Tab rendering

`src/app/studio/workspace.tsx` renders one open connection: sidebar, tab bar, and the active tab. The tab kinds are the `StudioTab` union in `src/shared/store/tab-utils.ts`. There are 12.

```mermaid
flowchart LR
    TABBAR["TabBar"] --> ROUTER{"workspace.tsx<br/>tab.kind"}

    ROUTER -->|"table"| TP["table-explorer<br/>TablePane (data and schema)"]
    ROUTER -->|"sql"| ED["query-editor<br/>EditorTab (lazy)"]
    ROUTER -->|"mongo-console"| ED
    ROUTER -->|"mongo"| MCP["MongoCollectionPane"]
    ROUTER -->|"activity"| ADT["activity<br/>ActivityDetailsTab"]
    ROUTER -->|"roles"| RT["RolesTab"]
    ROUTER -->|"monitor"| MT["server-monitor<br/>MonitorTab"]
    ROUTER -->|"compare"| CT["compare<br/>CompareTab"]
    ROUTER -->|"relation-diagram"| RD["relation-diagram<br/>RelationDiagramTab"]
    ROUTER -->|"aggregation"| AG["aggregation-builder<br/>AggregationTab"]
    ROUTER -->|"query-builder"| QB["query-builder<br/>QueryBuilderTab"]
    ROUTER -->|"new-table"| NT["schema-designer<br/>NewTableTab (lazy)<br/>or MongoNewCollectionTab"]

    TP -->|"Data"| GRID["shared data grid"]
    TP -->|"Schema"| ST["SchemaTab (lazy)"]
```

Code split boundaries: `Studio` (`src/App.tsx`), `EditorTab` and `NewTableTab` (`workspace.tsx`), and `SchemaTab` (`table-pane.tsx`).

---

## 5. Query flow

```mermaid
sequenceDiagram
    participant UI as Feature UI
    participant AD as Frontend adapter
    participant API as shared/api
    participant HOST as Tauri command or HTTP route
    participant CORE as dh-core db
    participant DB as Database
    participant ACT as activity log

    UI->>AD: QueryDetails (table, where, order)
    AD-->>UI: { sql, params } for that dialect
    UI->>API: run or stream
    API->>HOST: invoke() on desktop, /v1 on web
    HOST->>CORE: look up the connection, call its adapter
    CORE->>DB: parameterized statement
    DB-->>CORE: rows
    CORE-->>API: batches of 500 rows (Channel or NDJSON)
    API-->>UI: onChunk
    CORE->>ACT: one entry (statement, time, rows, error)
    ACT-->>UI: activity://entry (desktop)
```

Every streamed read uses `BATCH_ROWS = 500` (`crates/dh-core/src/db/stream.rs`). A running query can be stopped through `cancel_run` (desktop) or `/v1/c/{handle}/cancel` (web).

---

## 6. State and storage

```mermaid
flowchart LR
    subgraph Browser["localStorage"]
        ZS["dh-studio-store<br/>recent list (8), sidebar and panel layout,<br/>editor and format settings, shortcuts"]
        WEBC["dh.web.connections<br/>web build only"]
    end

    subgraph Memory["zustand StudioStore · memory"]
        LIVE["open connections, tabs, filters,<br/>staged edits, notifications"]
    end

    subgraph Files["app data folder · desktop"]
        CONNS["connections.json<br/>saved profiles, no secrets"]
        SEC["secrets.bin + secrets.key<br/>encrypted passwords and SSH secrets"]
        WS["workspace_state.json<br/>open connections, tabs, layout, editor text"]
        LIB["library.json<br/>saved queries and snippets"]
        ACTF["activity.json<br/>query history"]
        AIS["ai-secrets.bin<br/>AI provider keys"]
    end

    subgraph Rust["Rust process memory"]
        REG["db registry: live adapters"]
        RING["activity ring buffer (500)"]
    end

    Memory --- Browser
    Memory --- Files
    Memory --- Rust
```

- Saved connection profiles are keyed by display name, and each carries a permanent `id` (spec 0032) that renames keep. Tabs, layouts and history are filed under that id.
- Passwords on the desktop never sit in plain text: they live in the encrypted `secret_store`. The OS Keychain is read only once, to carry old entries over.
- On the web build the server keeps no connections. A password is written to `localStorage`, in plain text, only for a connection where you tick "Remember password in this browser"; otherwise it stays in memory.
- Restored connections are not reconnected automatically; `src/shared/store/workspace-persistence.ts` decides that.

---

## 7. AI assistant (desktop only)

`src-tauri/src/ai/` holds the app wide chat (specs 0026 and 0029). It stays off, and makes no network call, until you turn it on.

- `providers/`: Anthropic, Gemini, and OpenAI compatible chat.
- `agent/`: installed agents (Claude, Codex, and agents that speak ACP) run as child processes with their own tools switched off.
- `mcp.rs`: DH Studio's tools served to those agents as an MCP server on loopback, on a random port, behind a random bearer token.
- Every write the assistant wants goes through a write card you confirm. Keys stay in Rust (`ai-secrets.bin`); the webview only draws events.

---

## 8. Directory tree

```
src/
├── App.tsx, main.tsx
├── app/
│   ├── bootstrap.ts, splash-screen.tsx
│   └── studio/            # shell: studio, workspace (tab router), title bar, action bar,
│                          # activity bar, command palette, native menu
├── features/              # 19 folders
│   ├── activity/          # activity feed and details tab
│   ├── aggregation-builder/  # Mongo pipeline builder
│   ├── assistant/         # AI chat panel
│   ├── compare/           # table comparison tab
│   ├── connections/       # landing, connection forms, reopen
│   ├── data-export/       # export menu and format writers
│   ├── data-import/       # CSV, JSON and XLSX import
│   ├── inspector/         # JSON viewer
│   ├── notifications/     # bell and popover
│   ├── query-builder/     # visual SQL builder
│   ├── query-editor/      # SQL editor and Mongo console (CodeMirror)
│   ├── relation-diagram/  # schema relation diagram
│   ├── schema-designer/   # draft based DDL, new table and collection
│   ├── server-monitor/    # live sessions and kill (Postgres, Mongo)
│   ├── settings/
│   ├── table-dialogs/     # drop, duplicate and grants dialogs
│   ├── table-explorer/    # TablePane: data grid and schema
│   ├── updater/           # update check and dialog
│   └── workspace/         # sidebar trees and tab bar
├── shared/
│   ├── api/               # dispatch (desktop or web), streaming, adapters/ (SQL builders)
│   ├── components/        # data-grid/, diff-grid/, plan-view/, relation-canvas/, ui/, icons/
│   ├── hooks/
│   ├── lib/               # platform, runtime, dangerous SQL and write detection
│   ├── library/           # saved queries rules and dialog
│   ├── schema-drafts/
│   ├── store/             # zustand store and its slices, tab-utils, workspace persistence
│   └── theme/             # tokens, type scale, CodeMirror theme
└── web/                   # web build gate and leave confirm

src-tauri/src/
├── main.rs, lib.rs        # entry and command registration
├── commands/              # 15 files of Tauri commands
├── ai/                    # assistant: chat, providers, agent, tools, mcp
├── local_connections/     # connections.json
├── secret_store/          # secrets.bin
├── workspace_state.rs, library_store.rs, activity_store.rs
├── updater.rs, app_menu.rs, file_open.rs, legacy_servers.rs

crates/dh-core/src/
├── activity.rs            # ring buffer and pluggable emitter
├── ssh_tunnel.rs
├── api/                   # wire types (common/, mongo.rs)
└── db/                    # see crates/dh-core/src/db/AGENTS.md
    ├── adapter.rs, registry.rs, stream.rs, runs.rs
    ├── sqlite/, postgres/, mysql/, mongodb/
    ├── compare/, explain/, mongo_json/, mongo_sql/, read_only/, sql_builder/
    └── catalog.rs, query.rs, ddl.rs, documents.rs, import.rs, monitor.rs, pipeline.rs

crates/dh-server/src/
├── main.rs, config.rs     # environment settings
├── guard.rs               # Host, Origin, access key
├── registry.rs            # live handles with cap and idle timeout
├── connect.rs, bodies.rs
└── routes/                # the 49 /v1 routes
```

---

## 9. Key invariants

These match the rules in `AGENTS.md`; that file wins if they ever disagree.

- **One way deps:** `shell → features → shared`. The only known exception is `workspace → connections`.
- **Frontend adapters are pure builders:** `src/shared/api/adapters/` returns `{sql, params}` and never does IO. Rust owns execution.
- **Schema DDL is atomic:** `apply_schema_ops` runs all draft ops in one backend transaction. Grid row edits are not; they run as independent statements.
- **Large results stream in batches** (a Tauri `Channel` on desktop, NDJSON on the web), never loaded fully into memory.
- **MongoDB is first class:** full CRUD grid editing and the SQL editor, never a stripped mode.
- **Explain is built in Rust,** never in a frontend adapter. A PostgreSQL Explain Analyze runs inside a transaction that is rolled back.
- **No backend `.rs` file over 500 lines** outside test blocks.
