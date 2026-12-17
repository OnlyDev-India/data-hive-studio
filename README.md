<div align="center">

<img src="src-tauri/icons/128x128.png" width="84" alt="DH Studio icon" />

<h1 align="center">DH Studio</h1>

<p align="center"><strong>The free database client where every edit is reviewed before it touches your data.</strong></p>

<p align="center">
Works with SQLite, PostgreSQL, MySQL, MariaDB and MongoDB (Amazon DocumentDB too).
</p>

<p align="center">
<a href="https://github.com/OnlyDev-India/data-hive-studio/releases/latest"><img src="https://img.shields.io/github/v/release/OnlyDev-India/data-hive-studio?include_prereleases&label=release&color=4c1" alt="Latest release" /></a>
<a href="https://github.com/OnlyDev-India/data-hive-studio/releases"><img src="https://img.shields.io/github/downloads/OnlyDev-India/data-hive-studio/total" alt="Total downloads" /></a>
<a href="#download"><img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-informational" alt="Platforms" /></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache%202.0-blue" alt="License: Apache 2.0" /></a>
</p>

<p align="center">
If DH Studio saves you time, <a href="https://github.com/OnlyDev-India/data-hive-studio">give it a star on GitHub</a> so more people find it.<br/>
Website: <a href="https://dh-studio-frontend.vercel.app">dh-studio-frontend.vercel.app</a>
</p>

</div>

## Install

**macOS and Linux**

```sh
curl -fsSL https://github.com/OnlyDev-India/data-hive-studio/releases/latest/download/install.sh | sh
```

**Windows (PowerShell)**

```powershell
irm https://github.com/OnlyDev-India/data-hive-studio/releases/latest/download/install.ps1 | iex
```

One command downloads the right build for your computer, checks it, installs it, and opens DH Studio. Run it again any time to update. More options are in [Download](#download).

> **Status:** Beta. Builds are not code signed yet, so your OS may warn you on first launch (see [Download](#download)). Feedback is very welcome in [Issues](https://github.com/OnlyDev-India/data-hive-studio/issues) and [Discussions](https://github.com/OnlyDev-India/data-hive-studio/discussions).

<p align="center">
  <img src="screenshots/staged-edit.gif" width="820" alt="Editing two prices and a stock count in a products table. The changed cells turn highlighted, the Review dialog lists each change with its old and new value, and Apply writes them to the database.">
</p>

## Contents

- [Why DH Studio](#why-dh-studio)
- [Features](#features)
- [How it compares](#how-it-compares)
- [Download](#download)
- [Contributing](#contributing)
- [Roadmap](#roadmap)
- [Community](#community)
- [Development](#development)
- [Tech stack](#tech-stack)
- [License](#license)

## Why DH Studio

- **You see every change before it lands.** Edits stay staged and highlighted in the grid. Review shows each one with its old and new value, Copy to SQL opens the statements in the editor, and Undo throws them all away. Nothing is written until you press Apply.
- **Free and open source, for real.** Apache 2.0, no account, no telemetry. The only calls the app makes on its own are the update check and the AI providers you choose to set up.
- **Native and light.** A Rust core inside [Tauri](https://tauri.app/), drawn by your system's web view. No bundled browser engine.
- **Power tools in one app.** Explain plans, a live server monitor, table compare, a MongoDB aggregation builder, a visual query builder, import and export, and an AI assistant, all in the same window.

## Features

### Safe editing

- Edits stay staged and highlighted until you apply them. Review lists every change as old value and new value, and Undo drops them all.
- Copy to SQL (or Copy to NoSQL on MongoDB) opens the exact pending changes as statements in the editor, so you can read them or run them yourself.
- Mark a connection read only and DH Studio refuses writes on it. On SQL databases the database's own read only lock sits underneath as well.
- Stop a running query whenever you like.
- Schema changes open a review of every change before you apply them. On PostgreSQL and SQLite they run as one transaction, all or nothing.

<p align="center">
  <img src="screenshots/review-diff.png" width="820" alt="The Review changes dialog showing three staged edits to the products table, each row with its old value and new value side by side, and an Apply button.">
</p>

### MongoDB without compromise

- Full grid editing for collections: insert, update and delete documents, with the same staged review as SQL tables.
- A visual aggregation builder: build a pipeline stage by stage, no syntax to remember.
- Write SQL against MongoDB. Simple `SELECT` queries translate to a `find`.
- Amazon DocumentDB connects like any MongoDB server.

<p align="center">
  <img src="screenshots/mongo-aggregation.png" width="820" alt="The aggregation builder on an orders collection with three stages: match paid orders, unwind items, and group by SKU with a total. The result grid shows one row per SKU.">
</p>

### See what your queries do

- Explain plans as a readable tree on SQLite, PostgreSQL, MySQL and MongoDB.
- A live server monitor shows what is running right now, and lets you cancel or end a query.
- Large results stream in batches instead of loading all at once.

<p align="center">
  <img src="screenshots/explain-plan.png" width="820" alt="An explain plan for a query joining orders, order items and products with a filter, drawn as a tree of plan steps with their costs and row counts.">
</p>

### Design and compare

- A schema designer for tables, columns, constraints, indexes and triggers, with a review of every change before you apply it.
- A relation diagram that draws your tables and their foreign keys.
- A visual SQL query builder for when you would rather click than type.
- Compare two tables or collections: structure first, rows on demand. Sync the structure across, or export a data sync script.

<p align="center">
  <img src="screenshots/schema-designer.png" width="820" alt="The schema designer on the products table with a new weight_kg column added, and the Review schema changes dialog showing the new column and noting the change runs as one transaction.">
</p>

<p align="center">
  <img src="screenshots/compare.png" width="820" alt="A compare tab with the products table of a shop database on the left and a staging copy on the right, showing an extra column, changed prices, one added product and one removed product.">
</p>

### Move data in and out

- Import from CSV, JSON, JSONL and Excel.
- Export to CSV, JSON, SQL, Markdown and Excel.

### AI help

- Ask for a query in plain words. Bring your own key for Anthropic, OpenAI, Gemini or any OpenAI compatible API.
- Or use an agent you already have installed: Claude Code, Codex, Gemini CLI, opencode, or your own command.

### Everyday comfort

- A command palette to open tables, switch connections and run commands from the keyboard.
- Split view tabs: drag a tab to an edge to put tables and queries side by side.
- Query history that stays with each connection across restarts.
- Saved queries and snippets.
- SSH tunnels for PostgreSQL, MySQL, MariaDB and MongoDB.
- Saved passwords are encrypted on your computer (`AES-256-GCM`, in the app data folder).
- Automatic updates, with each update's signature checked before it installs.
- Open `.db`, `.sqlite` and `.sqlite3` files straight from Finder or Explorer.

<details>
<summary><strong>Team server and web build (early)</strong></summary>

<br/>

Self host a web build that connects to your databases, protected by one shared access key. No accounts yet. See [`crates/dh-server`](crates/dh-server), or run it with Docker:

```bash
bun run docker:server
```

</details>

## How it compares

As of December 2026. Each competitor fact links to the official page that states it.

|  | DH Studio | DBeaver Community | TablePlus | Beekeeper Studio (Community) |
| --- | --- | --- | --- | --- |
| **MongoDB in the free version** | Yes, with editing | [No, PRO only](https://dbeaver.io/download/) | [Yes, free limits apply](https://tableplus.com/) | [No, paid plans only](https://www.beekeeperstudio.io/pricing) |
| **Price** | Free | [Free](https://dbeaver.io/download/) | [Free with limits (2 tabs, 2 windows, 2 advanced filters); license from $99](https://tableplus.com/pricing) | [Free; paid plans from $9 per user per month, billed yearly](https://www.beekeeperstudio.io/pricing) |
| **Open source** | Yes, Apache 2.0 | [Yes, Apache 2.0](https://github.com/dbeaver/dbeaver) | [Sold as a paid license](https://tableplus.com/pricing) | [Yes, GPLv3](https://github.com/beekeeper-studio/beekeeper-studio) |
| **Edits held until you commit** | Yes, with an old and new value review | [Manual commit mode](https://dbeaver.com/docs/dbeaver/Auto-and-Manual-Commit-Modes/) | [Shows unsaved changes as UPDATE statements](https://tableplus.com/) | [Yes, staged until Apply](https://docs.beekeeperstudio.io/user_guide/editing-data/) |
| **Built on** | Tauri (Rust core, system web view) | [Java (Eclipse)](https://github.com/dbeaver/dbeaver) | [Native](https://tableplus.com/) | [Electron](https://github.com/beekeeper-studio/beekeeper-studio) |
| **Platforms** | macOS, Windows, Linux | [macOS, Windows, Linux](https://dbeaver.io/download/) | [macOS, Windows, Linux](https://tableplus.com/) | [macOS, Windows, Linux](https://docs.beekeeperstudio.io/) |

All of these are good tools. If a fact here is out of date, [open an issue](https://github.com/OnlyDev-India/data-hive-studio/issues) and we will fix it.

## Download

The one command in [Install](#install) is the quickest way. It downloads the right build for your computer, checks it against the release's `SHA256SUMS.txt`, installs it, and opens DH Studio. Files fetched this way carry no "downloaded from the internet" mark, so Gatekeeper and SmartScreen don't step in.

You can also grab a file from [Releases](https://github.com/OnlyDev-India/data-hive-studio/releases) in your browser. Builds aren't notarized or code signed yet, so a browser download needs one extra click on first launch (see below).

<details>
<summary><strong>More install options</strong></summary>

<br/>

No `curl`? Use `wget -qO- https://github.com/OnlyDev-India/data-hive-studio/releases/latest/download/install.sh | sh`.

On Linux the `.deb` and `.rpm` installs need root, so run it as `… | sudo sh`. The AppImage installs for your user and doesn't need `sudo`. If you leave `sudo` off when it's needed, the script stops before downloading anything and prints the exact command to run.

Run the same command again to update. It replaces the app in place and keeps your connections and settings.

Where it installs:

- macOS installs to `/Applications/DH Studio.app`. If that folder isn't writable by you, the script stops and prints the command to run again with `sudo`.
- Linux uses your package manager (`.deb` with apt, `.rpm` with dnf, yum or zypper), or else installs the AppImage to `~/.local/bin` with a menu entry. Only x86_64 is supported.
- Windows runs the normal setup wizard, installed for your user, so no admin prompt.

Options are environment variables: `DH_NO_LAUNCH=1` skips opening the app, `DH_FORMAT=deb|rpm|appimage` picks the Linux format, `DH_VERBOSE=1` shows the package manager output live on macOS and Linux, and `DH_SILENT=1` installs on Windows with no wizard. For example `curl -fsSL … | DH_FORMAT=appimage sh`, or `$env:DH_SILENT=1; irm … | iex`.

To install a specific version, swap `latest/download` for `download/v0.5.4` (any release from 0.5.4 on).

A note on trust: the checksum catches a broken or cut off download, but it lives in the same release as the files, so it can't protect against a compromised release. You're trusting this repo's GitHub releases either way.

</details>

<details>
<summary><strong>First launch after a browser download</strong></summary>

<br/>

Because the builds aren't code signed yet, your OS asks you to confirm once:

| Platform | First launch                                                                                                                                               |
| -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| macOS    | If the app won't open, go to System Settings, Privacy and Security, and click **Open Anyway**. On macOS 14 and older, right click the app and choose Open. |
| Windows  | SmartScreen shows "Windows protected your PC". Click **More info**, then **Run anyway**.                                                                   |
| Linux    | `.deb`/`.rpm` install normally. For `.AppImage`, `chmod +x` it first (needs `libfuse2` on Ubuntu 22.04+).                                                  |

</details>

<details>
<summary><strong>Smart App Control on Windows 11</strong></summary>

<br/>

If Smart App Control is on, it may block DH Studio even with the one line install, because the app isn't code signed yet. The only workaround today is turning Smart App Control off in Windows Security, App and browser control. Note that Windows doesn't let you turn it back on without a reset. Code signed builds are on the [Roadmap](#roadmap).

</details>

## Contributing

Pull requests are welcome. For anything large, please open an issue first so we can agree on the approach.
Before you open a PR, run `bun run lint`, `bun run typecheck`, `bun run test:unit` and `bun run test`, and make sure they pass.
Setup steps are in [Development](#development).

## Roadmap

These are next. Plans can change, and ideas are welcome in [Discussions](https://github.com/OnlyDev-India/data-hive-studio/discussions).

- **Charts from query results**, with dashboards you can save.
- **Code signed builds**, so the macOS and Windows warnings on first launch go away.
- **A top queries panel** in the server monitor, to find the queries that cost the most.

## Community

- Questions and ideas: [GitHub Discussions](https://github.com/OnlyDev-India/data-hive-studio/discussions)
- Bugs: [GitHub Issues](https://github.com/OnlyDev-India/data-hive-studio/issues)
- If DH Studio helps you, a [star](https://github.com/OnlyDev-India/data-hive-studio) helps other people find it.

## Development

You need [Bun](https://bun.sh/) and the [Rust toolchain](https://rustup.rs/), plus Tauri's own [prerequisites](https://tauri.app/start/prerequisites/) (for example WebView2 on Windows, and the usual build tools on Linux).

```bash
bun install
bun run tauri:dev     # desktop app, hot-reloading
```

Other useful scripts:

```bash
bun run tauri:build   # production desktop build
bun run lint          # eslint
bun run typecheck     # tsc
bun run test:unit     # frontend unit tests (vitest)
bun run test          # backend tests (cargo test -p dh-core)
bun run server        # run the optional team server locally
```

To get the demo data used in the screenshots, see [`scripts/demo-seed`](scripts/demo-seed).

## Tech stack

- **Frontend**: React 19, TypeScript, Zustand, Tailwind CSS, CodeMirror.
- **Backend**: Rust. [Tauri](https://tauri.app/) for the desktop shell, `dh-core` for the shared database and adapter logic, and `dh-server` (Axum) for the optional team server mode.

## License

Apache License 2.0. See [`LICENSE`](LICENSE).
