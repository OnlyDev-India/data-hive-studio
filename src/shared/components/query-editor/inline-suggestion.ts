import { Chunk } from "@codemirror/merge";
import {
  StateEffect,
  StateField,
  Text,
  type Extension,
  type Range,
} from "@codemirror/state";
import {
  Decoration,
  EditorView,
  WidgetType,
  showPanel,
  type DecorationSet,
  type Panel,
} from "@codemirror/view";

// The assistant's proposed editor text, shown as an inline diff against what
// the editor holds now (spec 0026 AC-6). The editor text only changes when a
// chunk is accepted. Any other edit diffs the proposal again against the new
// text, so your typing always wins (AC-19).

export interface SuggestionInput {
  text: string;
  note: string;
}

/** Shows a proposal (`null` clears it). */
export const setSuggestion = StateEffect.define<SuggestionInput | null>();
/** Replaces the proposal after one chunk was rejected. */
const setProposed = StateEffect.define<Text>();

interface Suggestion {
  proposed: Text;
  note: string;
  chunks: readonly Chunk[];
  deco: DecorationSet;
}

type ChunkRange = Pick<Chunk, "fromA" | "toA" | "fromB" | "toB">;

/** The edit that makes `a` match `b` over one chunk. Chunks are whole lines
 *  and their ends may point one past the document, so a chunk at the very
 *  end takes the line break before it instead. */
export function chunkEdit(a: Text, b: Text, c: ChunkRange) {
  let from = c.fromA;
  let to = Math.min(c.toA, a.length);
  let insFrom = c.fromB;
  let insTo = Math.min(c.toB, b.length);
  if (from > a.length) {
    // New lines after A's last line.
    from = to = a.length;
    insFrom = Math.max(0, c.fromB - 1);
  } else if (insFrom > b.length) {
    // A's last lines removed.
    from = Math.max(0, c.fromA - 1);
    insFrom = insTo = b.length;
  }
  return { from, to, insert: b.sliceString(insFrom, insTo) };
}

function swap(c: ChunkRange): ChunkRange {
  return { fromA: c.fromB, toA: c.toB, fromB: c.fromA, toB: c.toA };
}

/** The proposal with chunk `i` put back to the editor's text. */
export function rejectedProposal(doc: Text, proposed: Text, c: ChunkRange) {
  const edit = chunkEdit(proposed, doc, swap(c));
  return proposed.replace(edit.from, edit.to, Text.of(edit.insert.split("\n")));
}

export function toText(s: string): Text {
  return Text.of(s.replace(/\r\n?/g, "\n").split("\n"));
}

class ChunkWidget extends WidgetType {
  readonly index: number;
  readonly inserted: string;

  constructor(index: number, inserted: string) {
    super();
    this.index = index;
    this.inserted = inserted;
  }

  eq(other: ChunkWidget) {
    return other.index === this.index && other.inserted === this.inserted;
  }

  toDOM(view: EditorView) {
    const wrap = document.createElement("div");
    wrap.className = "cm-assist-chunk";
    if (this.inserted) {
      const pre = document.createElement("pre");
      pre.className = "cm-assist-ins";
      pre.textContent = this.inserted;
      wrap.appendChild(pre);
    }
    const actions = document.createElement("div");
    actions.className = "cm-assist-actions";
    actions.append(
      button("Accept", "cm-assist-accept", () => acceptChunk(view, this.index)),
      button("Reject", "cm-assist-reject", () => rejectChunk(view, this.index)),
    );
    wrap.appendChild(actions);
    return wrap;
  }

  ignoreEvent() {
    return true;
  }
}

function button(label: string, cls: string, onClick: () => void) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = `cm-assist-btn ${cls}`;
  b.textContent = label;
  b.addEventListener("mousedown", (e) => e.preventDefault());
  b.addEventListener("click", onClick);
  return b;
}

const removedLine = Decoration.line({ class: "cm-assist-del" });

function decorations(doc: Text, proposed: Text, chunks: readonly Chunk[]) {
  const ranges: Range<Decoration>[] = [];
  chunks.forEach((c, index) => {
    if (c.toA > c.fromA && c.fromA <= doc.length) {
      let pos = c.fromA;
      while (pos <= doc.length && pos < c.toA) {
        const line = doc.lineAt(pos);
        ranges.push(removedLine.range(line.from));
        pos = line.to + 1;
      }
    }
    const inserted =
      c.toB > c.fromB && c.fromB <= proposed.length
        ? proposed.sliceString(c.fromB, c.endB)
        : "";
    const widget = new ChunkWidget(index, inserted);
    let at: number;
    let side: number;
    if (c.fromA > doc.length) {
      at = doc.length;
      side = 1;
    } else if (c.toA > c.fromA) {
      at = Math.min(c.endA, doc.length);
      side = 1;
    } else {
      at = c.fromA;
      side = -1;
    }
    ranges.push(Decoration.widget({ widget, block: true, side }).range(at));
  });
  return Decoration.set(ranges, true);
}

function build(doc: Text, proposed: Text, note: string): Suggestion | null {
  const chunks = Chunk.build(doc, proposed);
  if (chunks.length === 0) return null;
  return { proposed, note, chunks, deco: decorations(doc, proposed, chunks) };
}

const suggestionField = StateField.define<Suggestion | null>({
  create: () => null,
  update(value, tr) {
    let proposed = value?.proposed ?? null;
    let note = value?.note ?? "";
    let changed = false;
    for (const e of tr.effects) {
      if (e.is(setSuggestion)) {
        proposed = e.value ? toText(e.value.text) : null;
        note = e.value?.note ?? "";
        changed = true;
      } else if (e.is(setProposed)) {
        proposed = e.value;
        changed = true;
      }
    }
    if (!proposed) return null;
    if (!changed && !tr.docChanged) return value;
    return build(tr.state.doc, proposed, note);
  },
  provide: (f) => [
    EditorView.decorations.from(f, (v) => v?.deco ?? Decoration.none),
    showPanel.from(f, (v) => (v ? suggestionPanel : null)),
  ],
});

function acceptChunk(view: EditorView, index: number) {
  const s = view.state.field(suggestionField, false);
  const c = s?.chunks[index];
  if (!s || !c) return;
  view.dispatch({
    changes: chunkEdit(view.state.doc, s.proposed, c),
    userEvent: "input.assist",
  });
}

function rejectChunk(view: EditorView, index: number) {
  const s = view.state.field(suggestionField, false);
  const c = s?.chunks[index];
  if (!s || !c) return;
  view.dispatch({
    effects: setProposed.of(rejectedProposal(view.state.doc, s.proposed, c)),
  });
}

export function acceptAll(view: EditorView) {
  const s = view.state.field(suggestionField, false);
  if (!s) return;
  view.dispatch({
    changes: s.chunks.map((c) => chunkEdit(view.state.doc, s.proposed, c)),
    effects: setSuggestion.of(null),
    userEvent: "input.assist",
  });
}

export function rejectAll(view: EditorView) {
  view.dispatch({ effects: setSuggestion.of(null) });
}

function suggestionPanel(view: EditorView): Panel {
  const dom = document.createElement("div");
  dom.className = "cm-assist-panel";
  const label = document.createElement("span");
  label.className = "cm-assist-label";
  const render = () => {
    const s = view.state.field(suggestionField, false);
    const n = s?.chunks.length ?? 0;
    label.textContent = `Assistant suggestion · ${n} ${n === 1 ? "change" : "changes"}${s?.note ? ` · ${s.note}` : ""}`;
  };
  render();
  const actions = document.createElement("div");
  actions.className = "cm-assist-actions";
  actions.append(
    button("Accept all", "cm-assist-accept", () => acceptAll(view)),
    button("Reject all", "cm-assist-reject", () => rejectAll(view)),
  );
  dom.append(label, actions);
  return { dom, top: true, update: render };
}

const suggestionTheme = EditorView.baseTheme({
  ".cm-assist-del": {
    backgroundColor: "var(--diff-remove)",
    textDecoration: "line-through",
    textDecorationColor: "var(--diff-remove-foreground)",
  },
  ".cm-assist-chunk": {
    borderLeft: "2px solid var(--diff-add-foreground)",
    margin: "2px 0",
  },
  ".cm-assist-ins": {
    margin: "0",
    padding: "0 6px",
    backgroundColor: "var(--diff-add)",
    color: "var(--diff-add-foreground)",
    font: "inherit",
    whiteSpace: "pre-wrap",
  },
  ".cm-assist-actions": {
    display: "flex",
    flexShrink: "0",
    gap: "4px",
    padding: "2px 6px",
  },
  // Mirrors the app's Button (ui/button.tsx): Accept is the default (accent
  // colored) variant, Reject the outline one. Tokens only, so the buttons
  // follow light/dark, the accent and the corner preset.
  ".cm-assist-btn": {
    display: "inline-flex",
    alignItems: "center",
    flexShrink: "0",
    whiteSpace: "nowrap",
    height: "20px",
    padding: "0 8px",
    fontFamily: "var(--font-sans-active)",
    fontSize: "0.6875rem",
    fontWeight: "500",
    lineHeight: "1rem",
    borderRadius: "var(--radius-control-active)",
    border: "1px solid transparent",
    cursor: "pointer",
    transition: "background-color 120ms, color 120ms",
  },
  ".cm-assist-btn:focus-visible": {
    outline: "none",
    boxShadow:
      "0 0 0 3px color-mix(in oklch, var(--ring) 50%, transparent)",
  },
  ".cm-assist-accept": {
    background: "var(--primary)",
    color: "var(--primary-foreground)",
  },
  ".cm-assist-accept:hover": {
    background: "color-mix(in oklch, var(--primary) 90%, transparent)",
  },
  ".cm-assist-reject": {
    background: "transparent",
    borderColor: "var(--border)",
    color: "var(--foreground)",
  },
  ".cm-assist-reject:hover": {
    background: "var(--accent)",
    color: "var(--accent-foreground)",
  },
  // The panel host keeps CodeMirror's (or One Dark's) own gray fill and
  // border unless the app's tokens replace them here.
  ".cm-panels.cm-panels-top:has(> .cm-assist-panel)": {
    background: "var(--muted)",
    color: "var(--muted-foreground)",
    borderBottom: "1px solid var(--border)",
  },
  ".cm-assist-panel": {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "8px",
    padding: "2px 4px 2px 8px",
    fontFamily: "var(--font-sans-active)",
    fontSize: "0.75rem",
    color: "var(--muted-foreground)",
    background: "var(--muted)",
  },
  ".cm-assist-label": {
    flex: "1 1 auto",
    minWidth: "0",
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
});

/** The inline suggestion: one stable extension, so its state survives the
 *  editor reconfiguring. */
export const inlineSuggestion: Extension = [suggestionField, suggestionTheme];

/** True while a proposal is showing. */
export function hasSuggestion(view: EditorView): boolean {
  return view.state.field(suggestionField, false) != null;
}
