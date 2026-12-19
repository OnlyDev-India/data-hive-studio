# DH Studio

## Stack

- **Language / Runtime**: TypeScript (frontend, React 19), Rust (backend)
- **Framework**: Tauri 2 desktop shell; Axum for the optional `dh-server` team server
- **Key dependencies**: Zustand, Tailwind CSS, CodeMirror, @tanstack/react-virtual
- **Package manager**: Bun

## Build approach

Tracer Bullet (each feature built end to end through every layer, working).

## Commands

```bash
bun install              # install
bun run tauri:dev        # dev server (hot reload)
bun run tauri:build      # production build
bun run lint             # eslint
bun run typecheck        # tsc
bun run test:unit        # frontend tests (vitest)
bun run test             # backend tests (cargo test -p dh-core)
bun test scripts/release # release script tests (Bun runner; vitest excludes scripts/)
```

## Specs

Stored outside the repo in the workspace `app-docs/` folder (`../app-docs/specs/`). Format: `app-docs/specs/NNNN-title.md`. The scope lives in `app-docs/scope/scope.md`. Skills that say `docs/` mean `app-docs/` (see [../AGENTS.md](../AGENTS.md)).

## Rules

- One-way deps: `shell → features → shared` (only known exception: `workspace → connections`).
- Frontend `adapters/` are pure builders (`{sql, params}`); Rust owns execution.
- Schema DDL is atomic (one transaction); grid row edits are not (independent statements).
- Large results stream back via a Tauri `Channel` in batches, never loaded fully into memory.
- MongoDB is first-class: full CRUD grid editing and the SQL editor, never a stripped mode.
- UI styling uses theme tokens only: the named type scale (`text-caption` … `text-display`), radius roles, and semantic colors (`--diff-*`, `--obj-*`, status). No raw Tailwind palette classes, hex literals, `uppercase` labels, or legacy `text-xs` / `rounded-md` names; `src/shared/theme/__tests__/token-usage.test.ts` fails CI on them.
- `tauri.conf.json` is the version source of truth; CI fails if package.json/Cargo.toml drift.
- No backend `.rs` file over 500 lines outside test blocks: split by job into `foo/mod.rs` plus topic files, and keep public paths through `pub use` (Tauri command modules use `pub use x::*`, so the handler paths in `src-tauri/src/lib.rs` stay unchanged).
- React Compiler is on (`vite.config.ts`, not in vitest): never write `x!.y` on a nullable `x` inside a closure, since the compiler reads it during render and crashes while `x` is null.
- Floating popups (dropdown menu, context menu, popover, tooltip, select) put their positioner on `z-110`, above Dialog's `z-100`; anything lower opens hidden behind the Settings dialog. A new floating primitive in `src/shared/components/ui/` uses `z-110` too (`ui/__tests__/overlay-layers.test.tsx` guards this).
- Tab labels in `tabLabel` (`src/shared/store/tab-utils.ts`) are fixed names; never number a new tab kind (`Compare`, not `Compare 2`).

## Context files

- [src/shared/components/data-grid/AGENTS.md](src/shared/components/data-grid/AGENTS.md): the virtualized grid — selection, fill-handle, staged edits
- [crates/dh-core/src/db/AGENTS.md](crates/dh-core/src/db/AGENTS.md): per-backend DB adapters and the Mongo BSON parser/renderer
- [src/features/compare/AGENTS.md](src/features/compare/AGENTS.md): the table comparison tab, its structure and row diffs, and the Rust merge behind them
- [src/features/server-monitor/AGENTS.md](src/features/server-monitor/AGENTS.md): the live server monitor tab, its poller and kill confirms, and the per engine Rust reads behind it

_Drafted by /audit from the repo, worth a quick human pass. Edit freely: once a line stops matching this draft, later runs treat it as curated and will flag rather than overwrite it._
