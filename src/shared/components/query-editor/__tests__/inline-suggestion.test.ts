import { afterEach, describe, expect, it } from "vitest";
import { Chunk } from "@codemirror/merge";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import {
  chunkEdit,
  inlineSuggestion,
  rejectedProposal,
  setSuggestion,
  toText,
} from "../inline-suggestion";

/** Applies every chunk of `b` onto `a`, the way Accept all does. */
function acceptAllOf(a: string, b: string): string {
  const ta = toText(a);
  const tb = toText(b);
  const changes = Chunk.build(ta, tb).map((c) => chunkEdit(ta, tb, c));
  return EditorState.create({ doc: a })
    .update({ changes })
    .state.doc.toString();
}

describe("chunkEdit", () => {
  const cases: [string, string][] = [
    ["", "select 1"],
    ["select 1", ""],
    ["a\nb", "a\nc\nd"],
    ["a\nb", "a"],
    ["a", "a\nb"],
    ["a\nb\nz", "a\nz"],
    ["a\nb\nc", "x\nb\ny"],
    ["select *\nfrom t\nwhere a = 1", "select id, name\nfrom t\nwhere a = 2\norder by id"],
  ];
  it.each(cases)("turns %j into %j", (a, b) => {
    expect(acceptAllOf(a, b)).toBe(b);
  });

  it("rejecting every chunk gives the editor text back", () => {
    const a = toText("a\nb\nc\nd");
    let proposed = toText("x\nb\ny\nd\ne");
    let chunks = Chunk.build(a, proposed);
    while (chunks.length > 0) {
      proposed = rejectedProposal(a, proposed, chunks[0]);
      chunks = Chunk.build(a, proposed);
    }
    expect(proposed.toString()).toBe(a.toString());
  });
});

describe("inline suggestion in the editor", () => {
  let view: EditorView | null = null;
  afterEach(() => {
    view?.destroy();
    view = null;
  });

  function mount(doc: string) {
    view = new EditorView({
      state: EditorState.create({ doc, extensions: [inlineSuggestion] }),
      parent: document.body,
    });
    return view;
  }

  function chunkButtons(v: EditorView, label: "Accept" | "Reject") {
    return Array.from(
      v.dom.querySelectorAll<HTMLButtonElement>(".cm-assist-chunk button"),
    ).filter((b) => b.textContent === label);
  }

  it("leaves the text alone until a chunk is accepted (AC-6)", () => {
    const v = mount("select *\nfrom users\nwhere id = 1");
    v.dispatch({
      effects: setSuggestion.of({
        text: "select id\nfrom users\nwhere id = 2",
        note: "narrow it",
      }),
    });
    expect(v.state.doc.toString()).toBe("select *\nfrom users\nwhere id = 1");
    expect(chunkButtons(v, "Accept")).toHaveLength(2);
    expect(v.dom.querySelector(".cm-assist-panel")?.textContent).toContain(
      "2 changes",
    );

    // Accept the first chunk only: just that line changes.
    chunkButtons(v, "Accept")[0].click();
    expect(v.state.doc.toString()).toBe("select id\nfrom users\nwhere id = 1");
    expect(chunkButtons(v, "Accept")).toHaveLength(1);

    // Reject the other: the text stays and the suggestion is gone.
    chunkButtons(v, "Reject")[0].click();
    expect(v.state.doc.toString()).toBe("select id\nfrom users\nwhere id = 1");
    expect(v.dom.querySelector(".cm-assist-panel")).toBeNull();
  });

  it("an empty editor gets the whole query as one insertion", () => {
    const v = mount("");
    v.dispatch({
      effects: setSuggestion.of({ text: "select 1;\nselect 2;", note: "" }),
    });
    expect(chunkButtons(v, "Accept")).toHaveLength(1);
    chunkButtons(v, "Accept")[0].click();
    expect(v.state.doc.toString()).toBe("select 1;\nselect 2;");
  });

  it("Accept all and Reject all act on every chunk", () => {
    const v = mount("a\nb\nc\nd");
    v.dispatch({ effects: setSuggestion.of({ text: "x\nb\ny\nd", note: "" }) });
    const panel = v.dom.querySelector(".cm-assist-panel")!;
    const accept_all = Array.from(panel.querySelectorAll("button")).find(
      (b) => b.textContent === "Accept all",
    )!;
    accept_all.click();
    expect(v.state.doc.toString()).toBe("x\nb\ny\nd");
    expect(v.dom.querySelector(".cm-assist-panel")).toBeNull();

    v.dispatch({ effects: setSuggestion.of({ text: "q", note: "" }) });
    Array.from(v.dom.querySelectorAll(".cm-assist-panel button"))
      .find((b) => b.textContent === "Reject all")!
      .dispatchEvent(new MouseEvent("click"));
    expect(v.state.doc.toString()).toBe("x\nb\ny\nd");
    expect(v.dom.querySelector(".cm-assist-panel")).toBeNull();
  });

  it("your typing wins: the proposal is diffed again (AC-19)", () => {
    const v = mount("select 1");
    v.dispatch({ effects: setSuggestion.of({ text: "select 2", note: "" }) });
    // Typing the proposal yourself leaves nothing to accept.
    v.dispatch({ changes: { from: 7, to: 8, insert: "2" } });
    expect(v.dom.querySelector(".cm-assist-panel")).toBeNull();
  });
});
