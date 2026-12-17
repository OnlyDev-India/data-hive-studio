# Contributing to DH Studio

Thanks for taking a look. This guide takes you from a fresh clone to a passing check run, and then to a pull request that is easy to review. If something here is wrong or unclear, that is a bug too, so please tell us.

## Contents

- [Before you start](#before-you-start)
- [What you need](#what-you-need)
- [Get the app running](#get-the-app-running)
- [Run the checks](#run-the-checks)
- [Where things live](#where-things-live)
- [Rules worth knowing](#rules-worth-knowing)
- [What a good pull request looks like](#what-a-good-pull-request-looks-like)
- [Reporting bugs and asking for features](#reporting-bugs-and-asking-for-features)
- [License](#license)

## Before you start

- For a small fix (a typo, a clear bug with an obvious fix), feel free to open a pull request straight away.
- For anything bigger (a new feature, a new database engine, a change to how editing works), we suggest you open an issue first and describe what you have in mind. That way nobody spends a weekend on something that clashes with work already in progress.
- Look through the [open issues](https://github.com/OnlyDev-India/data-hive-studio/issues) to see if someone already reported it or is working on it.

## What you need

- [Bun](https://bun.sh/), the package manager and script runner for the frontend.
- The [Rust toolchain](https://rustup.rs/), version 1.77.2 or newer (the minimum set in `src-tauri/Cargo.toml`). Installing through `rustup` is the easy way.
- Tauri's [prerequisites](https://tauri.app/start/prerequisites/) for your system, for example WebView2 on Windows or the Xcode command line tools on macOS.

On Linux (Debian or Ubuntu), these are the system packages the CI uses, so they are a good starting point:

```bash
sudo apt-get update
sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf
```

## Get the app running

```bash
git clone https://github.com/OnlyDev-India/data-hive-studio.git
cd data-hive-studio
bun install
bun run tauri:dev     # desktop app, hot reloading
```

The first `tauri:dev` compiles the whole Rust backend, so give it a few minutes. Later runs are much faster.

Other scripts you may find useful:

```bash
bun run tauri:build   # production desktop build
bun run server        # run the optional team server locally
bun run format        # format the frontend with Prettier
```

## Run the checks

Every pull request into `develop` or `main` runs the checks in [`.github/workflows/pr-checks.yml`](.github/workflows/pr-checks.yml). You can run the same ones on your machine before you push. These four catch almost everything:

```bash
bun run lint          # eslint
bun run typecheck     # tsc for the app
bun run test:unit     # frontend unit tests (vitest)
cargo test -p dh-core # backend tests (same as: bun run test)
```

The CI also runs these, so it is worth running them when your change touches the matching area:

```bash
bun run typecheck:test         # tsc for the test files (frontend changes)
bun run build                  # production frontend build (frontend changes)
cargo check --workspace        # whole Rust workspace compiles (backend changes)
cargo test -p dh-studio --lib  # desktop app unit tests (backend changes)
```

The frontend checks run when you change `src/` or the frontend config files. The backend checks run when you change `crates/`, `src-tauri/`, or the Cargo files. A docs only change skips both.

A few things that may surprise you:

- Some backend tests are marked `#[ignore]` because they need a live PostgreSQL database. The CI skips them too. If you work on that code, run them with `DH_TEST_DATABASE_URL=... cargo test -p dh-core -- --ignored`.
- A version check also runs: `src-tauri/tauri.conf.json` holds the real version, and `package.json` and `src-tauri/Cargo.toml` must match it. You only need to care about this if you bump the version, which maintainers usually do at release time.

## Where things live

| Path | What is there |
| --- | --- |
| `src/` | The React frontend. `app/` is the app shell, `features/` holds one folder per feature, `shared/` holds the grid, stores, theme and other shared pieces. |
| `src-tauri/` | The Tauri desktop shell: commands the frontend calls, native menus, saved secrets. |
| `crates/dh-core/` | The shared database logic. Each engine (SQLite, PostgreSQL, MySQL and MariaDB, MongoDB) has its adapter in `src/db/`. |
| `crates/dh-server/` | The optional team server (Axum) and the web build behind it. |
| `ARCHITECTURE.md` | A longer tour of how the pieces fit. |

Some folders carry their own `AGENTS.md` with notes on how that area works, for example `crates/dh-core/src/db/AGENTS.md` and `src/shared/components/data-grid/AGENTS.md`. They are written for people and coding agents alike, so they are worth a read before you change those areas.

## Rules worth knowing

These come from [`AGENTS.md`](AGENTS.md). Some of them are enforced by tests, so knowing them up front saves you a failed check.

- **Dependencies point one way:** `shell → features → shared`. A shared module never imports from a feature.
- **Rust runs the queries.** The frontend `adapters/` only build `{sql, params}`; execution happens in Rust.
- **MongoDB is first class.** It gets full grid editing and the SQL editor, never a cut down mode. If your change works for SQL engines, please make it work for Mongo too (or say in the PR why it doesn't apply).
- **Theme tokens only in the UI.** Use the named type scale (`text-caption` to `text-display`), the radius roles, and the semantic colors. No raw Tailwind palette classes, hex colors, or `uppercase` labels. `src/shared/theme/__tests__/token-usage.test.ts` fails the check if you slip.
- **Keep Rust files under 500 lines** (not counting test blocks). If a file grows past that, split it by job into `foo/mod.rs` plus topic files.
- **React Compiler is on.** Inside a closure, never write `x!.y` on a value that can be null; the compiler reads it during render and crashes.

## What a good pull request looks like

- **Small and focused.** One fix or one feature per pull request. Two unrelated changes are easier to review as two PRs.
- **Aimed at `develop`.** That is the working branch; `main` gets releases.
- **Says what and why.** A short description of what changed and the reason. Link the issue it closes (`Closes #123`).
- **Shows UI changes.** A screenshot or a short GIF, ideally in both light and dark themes.
- **Names what you tested.** Which databases you tried it against (SQLite, PostgreSQL, MySQL, MariaDB, MongoDB) and which OS.
- **Comes with tests** when it changes behavior: a vitest case for frontend logic, a Rust test for backend logic.
- **Passes the checks above** before you ask for review.
- **Keeps formatting quiet.** Run `bun run format` and `cargo fmt` so the diff shows only real changes.

Don't worry about getting all of this perfect on your first PR. We are happy to help you get it over the line.

## Reporting bugs and asking for features

Open a [new issue](https://github.com/OnlyDev-India/data-hive-studio/issues/new/choose) and pick a form:

- **Bug report:** something is broken or behaves in a way you did not expect.
- **Feature request:** something you wish DH Studio could do.

The forms ask for the details we need, like your DH Studio version (Settings, About) and your OS. Please never paste passwords, connection strings with credentials, or private data into an issue.

## License

DH Studio is licensed under the [Apache License 2.0](LICENSE). By contributing, you agree that your contributions are licensed under the same terms.
