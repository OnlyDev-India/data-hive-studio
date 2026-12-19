import { describe, it, expect } from "vitest";
import { Text } from "@codemirror/state";
import { statementRanges } from "@/shared/lib/utils";
import { trimmedRange } from "../statement-runner";

/** Regression check for the bug where every statement after the first lost
 *  its gutter run button: `statementRanges` gives statement N>1 a `start`
 *  sitting exactly on the newline right after statement N-1's `;`, and
 *  `Text.lineAt` attributes that boundary position to the PREVIOUS line —
 *  so anchoring a button by `doc.lineAt(stmt.start)` put every non-first
 *  statement's button on the wrong (already-taken) line. The fix trims each
 *  range down to its real content before anchoring. */

describe("statement line anchoring", () => {
  it("raw statementRanges boundary lands on the previous line (the bug)", () => {
    const doc = Text.of("SELECT 1;\nSELECT 2;\nSELECT 3;".split("\n"));
    // statementRanges always appends a trailing range after the final `;`
    // too (empty here) — the 3 real statements plus that one blank tail.
    const ranges = statementRanges(doc.toString());
    expect(ranges).toHaveLength(4);
    const stmt2 = ranges[1];
    // This is the bug: the raw start resolves to line 1, not line 2.
    expect(doc.lineAt(stmt2.start).number).toBe(1);
  });

  it("trimmedRange fixes every statement's anchor onto its own line", () => {
    const raw = "SELECT 1;\nSELECT 2;\nSELECT 3;";
    const doc = Text.of(raw.split("\n"));
    const ranges = statementRanges(raw).filter((r) =>
      raw.slice(r.start, r.end).trim(),
    );
    expect(ranges).toHaveLength(3);
    const lines = ranges.map((r) => {
      const trimmed = trimmedRange(raw.slice(r.start, r.end), r.start);
      return doc.lineAt(trimmed.start).number;
    });
    expect(lines).toEqual([1, 2, 3]);
  });
});

describe("leading comments", () => {
  // The run button and the frame box belong on the statement's first line of
  // code, not on a comment written above it.
  function firstCodeLine(raw: string, split?: "default" | "mysql") {
    const doc = Text.of(raw.split("\n"));
    return statementRanges(raw, split)
      .filter((r) => raw.slice(r.start, r.end).trim())
      .map((r) => {
        const t = trimmedRange(raw.slice(r.start, r.end), r.start, split);
        return doc.lineAt(t.start).number;
      });
  }

  it("skips a line comment above the statement", () => {
    expect(
      firstCodeLine("SELECT 1;\n-- select the users\nSELECT\n  *\nFROM t;"),
    ).toEqual([1, 3]);
  });

  it("skips stacked and block comments", () => {
    expect(
      firstCodeLine("-- one\n// two\n/* three\n four */\n\nSELECT 1;"),
    ).toEqual([6]);
  });

  it("skips MySQL hash comments only for MySQL", () => {
    expect(firstCodeLine("# note\nSELECT 1;", "mysql")).toEqual([2]);
  });

  it("keeps a comment that trails code on the same line", () => {
    const raw = "SELECT 1 -- inline\n;";
    const t = trimmedRange(raw.slice(0, raw.indexOf(";")), 0);
    expect(raw.slice(t.start, t.end)).toBe("SELECT 1 -- inline");
  });

  it("a comment only range trims to nothing", () => {
    const t = trimmedRange("\n-- just a note\n", 0);
    expect(t.end).toBeLessThanOrEqual(t.start);
  });
});
