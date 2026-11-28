import { beforeEach, describe, expect, it } from "vitest";
import { useAssistantStore } from "../assistant";

describe("useAssistantStore", () => {
  beforeEach(() => {
    useAssistantStore.setState({ editorSuggestion: {} });
  });

  it("hands an editor suggestion to its tab once", () => {
    const s = useAssistantStore.getState();
    s.suggestEditorText("sql:1", { text: "select 1", note: "simple" });
    expect(s.takeEditorSuggestion("sql:2")).toBeNull();
    expect(s.takeEditorSuggestion("sql:1")).toEqual({
      text: "select 1",
      note: "simple",
    });
    expect(
      useAssistantStore.getState().takeEditorSuggestion("sql:1"),
    ).toBeNull();
  });
});
