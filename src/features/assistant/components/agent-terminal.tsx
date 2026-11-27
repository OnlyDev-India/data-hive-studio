import { useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import "@xterm/xterm/css/xterm.css";
import { AlertCircle, Loader2, RotateCcw } from "lucide-react";
import { aiPtyInput, aiPtyResize, aiPtySnapshot } from "@/shared/api";
import { useIsDark } from "@/shared/theme/theme";
import {
  decodeBase64,
  onPtyOutput,
  useAssistantStore,
} from "@/shared/store/assistant";
import { Button } from "@/shared/components/ui";
import { assistantErrorMessage } from "../lib/use-assistant-session";
import { domRgbOf, monoFont, terminalTheme } from "../lib/terminal-theme";

function sessionOf(tabKey: string): string | null {
  return useAssistantStore.getState().conversations[tabKey]?.session_id ?? null;
}

function openLink(uri: string) {
  void import("@tauri-apps/plugin-opener")
    .then(({ openUrl }) => openUrl(uri))
    .catch(() => {});
}

/** An installed agent's real CLI (spec 0027 AC-1, AC-5): xterm.js drawn
 *  from the output Rust sends, with your keys sent straight back. Mounting
 *  with no live session starts the CLI at the fitted size; mounting on a
 *  live one redraws its kept output first. */
export function AgentTerminal({
  tabKey,
  label,
  start,
}: {
  tabKey: string;
  label: string;
  start: (cols: number, rows: number) => Promise<string | null>;
}) {
  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const dark = useIsDark();
  const [error, setError] = useState<string | null>(null);
  // Until the CLI draws its first output (or the kept output is redrawn),
  // the panel shows that it is starting.
  const [awaitingOutput, setAwaitingOutput] = useState(true);
  const sessionId = useAssistantStore(
    (s) => s.conversations[tabKey]?.session_id ?? null,
  );
  const exited = useAssistantStore(
    (s) => s.conversations[tabKey]?.exited ?? null,
  );
  // The latest `start`, for the mount effect and the restart below.
  const startRef = useRef(start);
  useEffect(() => {
    startRef.current = start;
  });

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const term = new Terminal({
      fontFamily: monoFont(host),
      fontSize: 12,
      lineHeight: 1.2,
      cursorBlink: true,
      allowProposedApi: false,
      scrollback: 5000,
      theme: terminalTheme(domRgbOf(host)),
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new WebLinksAddon((_e, uri) => openLink(uri)));
    term.open(host);
    fit.fit();
    termRef.current = term;

    // Output that arrives while the kept output is still loading waits, so
    // the screen is drawn in order.
    let pending: Uint8Array[] | null = [];
    const offOutput = onPtyOutput(tabKey, (bytes) => {
      setAwaitingOutput(false);
      if (pending) pending.push(bytes);
      else term.write(bytes);
    });
    const flush = () => {
      for (const b of pending ?? []) term.write(b);
      pending = null;
    };

    const live = sessionOf(tabKey);
    if (live) {
      void aiPtySnapshot(live)
        .then((data) => {
          term.write(decodeBase64(data));
          setAwaitingOutput(false);
        })
        .catch(() => {})
        .finally(() => {
          flush();
          void aiPtyResize(live, term.cols, term.rows).catch(() => {});
        });
    } else {
      flush();
      void startRef.current(term.cols, term.rows).then(setError);
    }

    const onData = term.onData((data) => {
      const id = sessionOf(tabKey);
      if (id) void aiPtyInput(id, data).catch(() => {});
    });
    const onResize = term.onResize(({ cols, rows }) => {
      const id = sessionOf(tabKey);
      if (id) void aiPtyResize(id, cols, rows).catch(() => {});
    });
    const observer = new ResizeObserver(() => {
      if (host.clientWidth > 0 && host.clientHeight > 0) fit.fit();
    });
    observer.observe(host);
    term.focus();

    return () => {
      observer.disconnect();
      onData.dispose();
      onResize.dispose();
      offOutput();
      term.dispose();
      termRef.current = null;
    };
  }, [tabKey]);

  // The app's light and dark switch recolors the live terminal. Read on the
  // next frame: the theme's class lands on the root after this effect.
  useEffect(() => {
    const frame = requestAnimationFrame(() => {
      const host = hostRef.current;
      const term = termRef.current;
      if (host && term) term.options.theme = terminalTheme(domRgbOf(host));
    });
    return () => cancelAnimationFrame(frame);
  }, [dark]);

  // The session ended under the view (the tab's database changed, access
  // changed, Clear): start a fresh CLI on a clean screen.
  const hadSession = useRef(false);
  useEffect(() => {
    if (sessionId) {
      hadSession.current = true;
      return;
    }
    const term = termRef.current;
    if (!hadSession.current || exited || !term) return;
    hadSession.current = false;
    term.reset();
    void startRef.current(term.cols, term.rows).then(setError);
  }, [sessionId, exited]);

  function restart() {
    const term = termRef.current;
    if (!term) return;
    term.reset();
    setError(null);
    setAwaitingOutput(true);
    void startRef.current(term.cols, term.rows).then(setError);
    term.focus();
  }

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <div
        ref={hostRef}
        className="bg-chrome min-h-0 flex-1 px-2 py-1.5"
        aria-label={`${label} terminal`}
      />
      {awaitingOutput && !error && !exited && (
        <div
          role="status"
          className="bg-chrome text-small text-muted-foreground absolute inset-0 flex items-center justify-center gap-2"
        >
          <Loader2 className="size-4 animate-spin" />
          Starting {label}…
        </div>
      )}
      {(exited || error) && (
        <div className="bg-background flex shrink-0 flex-col gap-2 border-t px-3 py-2">
          <div className="text-small text-foreground flex items-center gap-2">
            <AlertCircle className="text-destructive size-3.5 shrink-0" />
            {exited
              ? `${label} exited${exited.code === null ? "" : ` with code ${exited.code}`}.`
              : assistantErrorMessage(error ?? "")}
          </div>
          {exited?.tail && (
            <pre className="bg-muted rounded-control text-caption text-muted-foreground max-h-40 overflow-auto p-2 font-mono whitespace-pre-wrap">
              {exited.tail}
            </pre>
          )}
          <div>
            <Button size="sm" variant="outline" onClick={restart}>
              <RotateCcw className="size-3" />
              Start fresh
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}
