import { describe, expect, it } from "vitest";
import { render, waitFor } from "@testing-library/react";
import { QueryEditor } from "../index";

const HANDLERS = { onChange: () => {}, onRun: () => {}, onRunTarget: () => {} };

// CodeMirror draws its panels (the inline AI suggestion bar) on z-index 300
// inside `.cm-editor`. Unless the editor forms its own stacking context, that
// layer competes with the whole page and paints above the Settings dialog
// (z-100). The editor root must isolate so the bar stays inside the editor.
describe("QueryEditor stacking", () => {
  it.each(["sql", "js"] as const)(
    "keeps CodeMirror's layers inside the %s editor",
    async (language) => {
      const { container } = render(
        <QueryEditor {...HANDLERS} value="select 1" language={language} />,
      );

      const editor = await waitFor(() => {
        const el = container.querySelector(".cm-editor");
        expect(el).not.toBeNull();
        return el as HTMLElement;
      });

      expect(getComputedStyle(editor).isolation).toBe("isolate");
    },
  );
});
