// Checks that the app, its README and the live website name the same engines
// (app spec 0034, AC-3, AC-4; website spec 0013, AC-12). Run by the release
// workflow's `check-website-engines` job: `bun scripts/release/check-website-engines.ts`.
// The parsing is pure and tested in check-website-engines.test.ts; only main() reads
// files and the network.

export interface SiteEngines {
  readonly engines: readonly {
    readonly name: string;
    readonly appKind: string;
    readonly compatible: readonly { readonly name: string; readonly appKind: string }[];
  }[];
}

/**
 * The serde values of `DbKind`'s variants, lowercased as `rename_all = "lowercase"`
 * does. Comments (including doc comments) and attributes are ignored.
 */
export const dbKinds = (rust: string): readonly string[] => {
  const body = /pub\s+enum\s+DbKind\s*\{([\s\S]*?)\n\}/.exec(rust)?.[1];
  if (body === undefined) throw new Error("No `pub enum DbKind { ... }` found in connection.rs.");
  return body
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((line) => line.replace(/\/\/.*$/, "").replace(/#\[[^\]]*\]/g, "").trim())
    .flatMap((line) => line.split(","))
    .map((part) => part.trim())
    .filter((part) => /^[A-Z][A-Za-z0-9]*$/.test(part))
    .map((variant) => variant.toLowerCase());
};

const splitNames = (list: string): readonly string[] =>
  list
    .split(/,\s*|\s+and\s+/)
    .map((name) => name.trim())
    .filter((name) => name !== "");

/**
 * The names in the README's "Works with" line, for example
 * "Works with SQLite, PostgreSQL and MongoDB (Amazon DocumentDB too)." A
 * parenthesized "X too" counts as a name.
 */
export const readmeNames = (readme: string): readonly string[] => {
  const line = readme.split("\n").find((text) => text.trim().startsWith("Works with "));
  if (line === undefined) throw new Error('No line starting with "Works with " in README.md.');
  const list = line.trim().replace(/^Works with\s+/, "").replace(/\.$/, "");
  const extras = [...list.matchAll(/\(([^)]*?)\s+too\)/g)].flatMap((match) => splitNames(match[1] ?? ""));
  return [...splitNames(list.replace(/\s*\([^)]*\)/g, "")), ...extras];
};

const sorted = (items: Iterable<string>): readonly string[] => [...new Set(items)].sort();

const differences = (label: string, expected: readonly string[], site: readonly string[], source: string): readonly string[] => [
  ...expected.filter((item) => !site.includes(item)).map((item) => `${label} "${item}" is in ${source} but not in the website's /engines.json.`),
  ...site.filter((item) => !expected.includes(item)).map((item) => `${label} "${item}" is in the website's /engines.json but not in ${source}.`),
];

/** Every difference between the app, the README and the site; empty when they agree. `onSite: false` engines count. */
export const engineDrift = (kinds: readonly string[], names: readonly string[], site: SiteEngines): readonly string[] => {
  const siteKinds = sorted(site.engines.flatMap((engine) => [engine.appKind, ...engine.compatible.map((item) => item.appKind)]));
  const siteNames = sorted(site.engines.flatMap((engine) => [engine.name, ...engine.compatible.map((item) => item.name)]));
  return [
    ...differences("App kind", sorted(kinds), siteKinds, "DbKind (crates/dh-core/src/api/common/connection.rs)"),
    ...differences("Engine name", sorted(names), siteNames, "the README's Works with line"),
  ];
};

const main = async (): Promise<void> => {
  const websiteUrl = process.env.WEBSITE_URL;
  if (websiteUrl === undefined || websiteUrl === "") throw new Error("WEBSITE_URL is not set.");
  const [rust, readme] = await Promise.all([
    Bun.file("crates/dh-core/src/api/common/connection.rs").text(),
    Bun.file("README.md").text(),
  ]);
  const response = await fetch(`${websiteUrl}/engines.json?run=${process.env.GITHUB_RUN_ID ?? Date.now()}`);
  if (!response.ok) throw new Error(`${websiteUrl}/engines.json answered ${response.status}.`);
  const site = (await response.json()) as SiteEngines;

  const problems = engineDrift(dbKinds(rust), readmeNames(readme), site);
  if (problems.length > 0) {
    console.error(`::error::The app, README and website disagree on engines (${problems.length}):`);
    problems.forEach((problem) => console.error(`  - ${problem}`));
    console.error("Fix the website's src/content/engines/engines.yaml or the README, then rerun this job.");
    process.exit(1);
  }
  console.log(`The app, README and website name the same ${site.engines.length} engines.`);
};

if (import.meta.main) {
  await main();
}
