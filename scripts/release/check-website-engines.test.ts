import { describe, expect, it } from "bun:test";
import { dbKinds, engineDrift, readmeNames, type SiteEngines } from "./check-website-engines";

// App spec 0034, AC-6. Run with `bun test scripts/release`.

const ENUM = `
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbKind {
    Sqlite,
    #[allow(dead_code)]
    Postgres,
    Mysql,
    /// MariaDB: served by the same adapter as \`Mysql\` (spec 0025), which
    /// branches on the server it detects, never on this variant.
    Mariadb,
    #[allow(dead_code)]
    Mongodb,
    /// Amazon DocumentDB — speaks the MongoDB wire protocol, so it's
    /// connected to identically to \`Mongodb\`. Kept as a distinct variant.
    #[allow(dead_code)]
    DocumentDb,
}

impl DbKind {
    pub fn pretty(self) -> &'static str { "x" }
}
`;

const README = `# DH Studio

<p align="center">
Works with SQLite, PostgreSQL, MySQL, MariaDB and MongoDB (Amazon DocumentDB too).
</p>
`;

const SITE: SiteEngines = {
  engines: [
    { name: "SQLite", appKind: "sqlite", compatible: [] },
    { name: "PostgreSQL", appKind: "postgres", compatible: [] },
    { name: "MySQL", appKind: "mysql", compatible: [] },
    { name: "MariaDB", appKind: "mariadb", compatible: [] },
    { name: "MongoDB", appKind: "mongodb", compatible: [{ name: "Amazon DocumentDB", appKind: "documentdb" }] },
  ],
};

describe("dbKinds", () => {
  it("reads today's enum, lowercased as serde does", () => {
    expect(dbKinds(ENUM)).toEqual(["sqlite", "postgres", "mysql", "mariadb", "mongodb", "documentdb"]);
  });

  it("ignores a doc comment holding a word that looks like a variant", () => {
    const withComment = ENUM.replace("    Sqlite,", "    /// Redis,\n    // Oracle,\n    Sqlite,");
    expect(dbKinds(withComment)).not.toContain("redis");
    expect(dbKinds(withComment)).not.toContain("oracle");
  });

  it("throws when there is no DbKind enum", () => {
    expect(() => dbKinds("pub enum Other { A }")).toThrow("DbKind");
  });
});

describe("readmeNames", () => {
  it("reads today's README line, counting the X too", () => {
    expect(readmeNames(README)).toEqual(["SQLite", "PostgreSQL", "MySQL", "MariaDB", "MongoDB", "Amazon DocumentDB"]);
  });
});

describe("engineDrift", () => {
  it("passes today's data", () => {
    expect(engineDrift(dbKinds(ENUM), readmeNames(README), SITE)).toEqual([]);
  });

  it("names a new variant missing from the site", () => {
    const kinds = dbKinds(ENUM.replace("    Sqlite,", "    Sqlite,\n    Redis,"));
    expect(engineDrift(kinds, readmeNames(README), SITE)).toEqual([
      'App kind "redis" is in DbKind (crates/dh-core/src/api/common/connection.rs) but not in the website\'s /engines.json.',
    ]);
  });

  it("names a README name missing from the site", () => {
    const readme = README.replace("MariaDB and", "MariaDB, DuckDB and");
    expect(engineDrift(dbKinds(ENUM), readmeNames(readme), SITE)).toEqual([
      'Engine name "DuckDB" is in the README\'s Works with line but not in the website\'s /engines.json.',
    ]);
  });

  it("names a site engine the app and README lack, even when it is off the site", () => {
    const site: SiteEngines = { engines: [...SITE.engines, { name: "Oracle", appKind: "oracle", compatible: [] }] };
    expect(engineDrift(dbKinds(ENUM), readmeNames(README), site)).toEqual([
      'App kind "oracle" is in the website\'s /engines.json but not in DbKind (crates/dh-core/src/api/common/connection.rs).',
      'Engine name "Oracle" is in the website\'s /engines.json but not in the README\'s Works with line.',
    ]);
  });
});
