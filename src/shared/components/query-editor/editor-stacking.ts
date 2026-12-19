import { EditorView } from "@codemirror/view";

/** CodeMirror puts its panels (the inline AI suggestion bar) on z-index 300
 *  directly inside `.cm-editor`, which forms no stacking context of its own,
 *  so the bar painted above the Settings dialog (z-100). Isolating the editor
 *  keeps every CodeMirror layer inside it. Tooltips render into
 *  `getTooltipRoot()` outside the editor, so they are not affected. */
export const editorStackingTheme = EditorView.baseTheme({
  "&": { isolation: "isolate" },
});
