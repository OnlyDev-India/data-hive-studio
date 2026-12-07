// Thin re-export barrel. `client.ts` used to be one 1090-line file; it's now
// split by domain (dispatch primitives, connection lifecycle + DDL, query
// execution, streaming) but kept as the single import path since
// most of the app already imports from here (directly or via the
// `shared/api` barrel) and there's no reason to force a mass path rewrite.
export * from "./dispatch";
export * from "./env";
export * from "./read-only";
export * from "./connection";
export * from "./import";
export * from "./query";
export * from "./explain";
export * from "./monitor";
export * from "./streaming";
export * from "./compare";
export * from "./relation-graph";
export * from "./pipeline";
export * from "./sql-builder";
export * from "./local-connections";
export * from "./workspace-state";
export * from "./mysql-charsets";
export * from "./ai";
