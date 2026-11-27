import { describe, expect, it } from "vitest";
import { editorRequest } from "../assistant-requests";
import { recordRunOutcome } from "../handles";

describe("editorRequest (spec 0029 AC-32)", () => {
  it("Fix carries the failed statement and the database error", () => {
    expect(editorRequest("fix", "sql:t1").ok).toBe(false);
    recordRunOutcome("sql:t1", "selct 1", 'syntax error at "selct"');
    const r = editorRequest("fix", "sql:t1");
    expect(r.ok && r.out).toEqual({
      text: "",
      mode: "fix",
      tab_id: "sql:t1",
      statement: "selct 1",
      last_error: 'syntax error at "selct"',
    });
    recordRunOutcome("sql:t1", "select 1", null);
    expect(editorRequest("fix", "sql:t1").ok).toBe(false);
  });

  it("Cmd+K needs a request, Explain needs some text", () => {
    const ask = editorRequest("cmdk", "sql:none", "  ");
    expect(!ask.ok && ask.error).toMatch(/Say what/);
    const explain = editorRequest("explain", "sql:none");
    expect(!explain.ok && explain.error).toMatch(/empty/);
    const cmdk = editorRequest("cmdk", "sql:none", "count orders");
    expect(cmdk.ok && cmdk.out.mode).toBe("cmdk");
  });
});
