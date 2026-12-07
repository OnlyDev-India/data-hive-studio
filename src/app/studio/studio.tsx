import { useCallback, useEffect, useMemo, useState } from "react";
import { AlertTriangle } from "lucide-react";
import { EdgePanelSlot } from "@/shared/components/edge-panel-slot";
import {
  getActivity,
  setSaveAppActivity,
  type ActivityEntry,
} from "@/shared/api";
import { WEB, webRelease } from "@/shared/api/web";
import { useStudioStore } from "@/shared/store";
import { useAppShortcut, useShortcuts } from "@/shared/hooks/use-shortcut";
import { AssistantDock } from "@/features/assistant";
import { ActivityBar } from "./activity-bar";
import { ActionBar } from "./action-bar";
import { Landing } from "@/features/connections";
import { NotificationToast } from "@/features/notifications";
import { Sidebar } from "@/features/workspace";
import { CommandPalette } from "./command-palette";
import { CollectionPickerHost } from "@/shared/components/collection-picker";
import { PickTableHost } from "@/features/query-builder";
import { LeaveConfirm } from "@/web/LeaveConfirm";
import { DisconnectDialog } from "@/shared/components/disconnect-dialog";
import { UpdateDialog } from "@/features/updater";
import { SettingsHost } from "@/features/settings";
import { ImportDialog } from "@/features/data-import";
import { TableDialogsHost } from "@/features/table-dialogs";
import Workspace from "./workspace";

export function Studio() {
  const open = useStudioStore((s) => s.open);
  const activeId = useStudioStore((s) => s.activeId);
  const view = useStudioStore((s) => s.view);
  const setView = useStudioStore((s) => s.setView);
  const leftPanelOpen = useStudioStore((s) => s.leftPanelOpen);
  const leftPanelMode = useStudioStore((s) => s.leftPanelMode);
  const sidebarWidth = useStudioStore((s) => s.sidebarWidth);

  // Web mode: intercept reload shortcuts with an in-app confirm dialog while
  // at least one database is connected. No native beforeunload popup —
  // browsers can't render custom UI on tab close, so only interceptable
  // leave paths (Cmd/Ctrl+R, Shift variants, F5) show the dialog.
  const [leave_open, set_leave_open] = useState(false);
  const connected = useStudioStore((s) => s.open.length > 0);
  // The app wide assistant panel (spec 0029 AC-1); the web build has none.
  const toggleAssistant = useStudioStore((s) => s.toggleAssistant);
  const assistantKeys = useAppShortcut("app.toggleAssistant");
  useShortcuts([{ ...assistantKeys, handler: toggleAssistant }], {
    enabled: !WEB,
  });
  useShortcuts(
    [
      {
        key: "r",
        mod: true,
        stopPropagation: true,
        handler: () => set_leave_open(true),
      },
      { key: "F5", stopPropagation: true, handler: () => set_leave_open(true) },
    ],
    { enabled: WEB && connected, capture: true },
  );

  // Web mode: release server-side connection pools when the page unloads
  // (tab close, navigation) so the server frees resources immediately instead
  // of waiting for the idle timeout. Use keepalive fire-and-forget requests —
  // we can't await in beforeunload.
  useEffect(() => {
    if (!WEB) return;
    const release = () => {
      for (const c of useStudioStore.getState().open) webRelease(c.id);
    };
    window.addEventListener("pagehide", release);
    window.addEventListener("beforeunload", release);
    return () => {
      window.removeEventListener("pagehide", release);
      window.removeEventListener("beforeunload", release);
    };
  }, []);

  // "Open with DH Studio" / double-clicking a .db file with it set as the
  // default app (tauri.conf.json's bundle.fileAssociations), WHILE the app
  // is already running — the cold-start case (app not running yet) is
  // instead handled by `runStartupBootstrap` (src/app/bootstrap.ts) before
  // Studio ever mounts, so the workspace it opens is there from this
  // component's very first render instead of flashing Landing first.
  // Desktop-only; web mode has no OS file-open concept.
  useEffect(() => {
    if (WEB) return;
    let unlisten: (() => void) | null = null;
    let cancelled = false;
    void (async () => {
      const [{ listen }, { openFileFromOs }] = await Promise.all([
        import("@tauri-apps/api/event"),
        import("@/features/connections/lib/reopen"),
      ]);
      const un = await listen<string>("file-associations://open", (e) => {
        void openFileFromOs(e.payload);
      });
      if (cancelled) {
        un();
        return;
      }
      unlisten = un;
    })();
    return () => {
      cancelled = true;
      unlisten?.();
      unlisten = null;
    };
  }, []);

  // Native menu bar (src-tauri/src/app_menu.rs): dispatch clicks into the
  // store, and keep the File menu's connection-only items enabled only
  // while a connection's workspace is actually showing — matches the
  // in-app dropdown's behavior of only offering those from within a
  // connection, not the Home screen. Desktop-only.
  useEffect(() => {
    if (WEB) return;
    let unlisten: (() => void) | null = null;
    let cancelled = false;
    void (async () => {
      const [{ listen }, { handleMenuAction }] = await Promise.all([
        import("@tauri-apps/api/event"),
        import("./native-menu"),
      ]);
      const un = await listen<string>("menu-action", (e) => {
        handleMenuAction(e.payload);
      });
      if (cancelled) {
        un();
        return;
      }
      unlisten = un;
    })();
    return () => {
      cancelled = true;
      unlisten?.();
      unlisten = null;
    };
  }, []);
  useEffect(() => {
    if (WEB) return;
    const active =
      open.length === 0
        ? null
        : (open.find((c) => c.id === activeId) ?? open[0]);
    void import("./native-menu").then(({ syncMenuContext }) =>
      syncMenuContext(
        view === "workspace" && open.length > 0,
        active?.kind === "mongodb",
      ),
    );
  }, [view, open, activeId]);

  // Hydrate the backend command log once, then live-subscribe to new entries.
  // Mounted at the shell level so the feed runs regardless of which view or
  // connection is active.
  useEffect(() => {
    if (WEB) {
      // Web mode: no Tauri event stream — just load the initial activity snapshot.
      void (async () => {
        try {
          const entries = await getActivity(500);
          useStudioStore.getState().setActivity(entries);
        } catch {
          /* backend not ready */
        }
      })();
      return;
    }

    let unlisten: (() => void) | null = null;
    let cancelled = false;
    void (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      const un = await listen<ActivityEntry>("activity://entry", (e) => {
        useStudioStore.getState().pushActivity(e.payload);
      });
      if (cancelled) {
        un();
        return;
      }
      unlisten = un;
      try {
        await setSaveAppActivity(useStudioStore.getState().saveAppActivity);
        const entries = await getActivity(500);
        if (!cancelled) useStudioStore.getState().setActivity(entries);
      } catch {
        /* backend not ready yet */
      }
    })();
    return () => {
      cancelled = true;
      unlisten?.();
      unlisten = null;
    };
  }, []);

  // The left edge holds ONE panel slot; the activity bar's icons just pick
  // which mode it shows (see `selectLeftPanel`/`openLeftPanel` in the
  // store) — open/closed behaves identically no matter which mode that is.
  const on_home = useCallback(() => {
    const s = useStudioStore.getState();
    if (view === "home") {
      s.selectLeftPanel("tables");
      return;
    }
    setView("home");
    s.openLeftPanel("tables");
  }, [view, setView]);

  const show_tables = useCallback(() => {
    const s = useStudioStore.getState();
    if (view !== "workspace") {
      setView("workspace");
      s.openLeftPanel("tables");
      return;
    }
    s.selectLeftPanel("tables");
  }, [view, setView]);

  const show_activity = useCallback(() => {
    const s = useStudioStore.getState();
    // From the landing page, Activity navigates INTO the studio (same
    // semantics as the Tables button) with the feed panel open.
    if (view !== "workspace") {
      setView("workspace");
      s.openLeftPanel("activity");
      return;
    }
    s.selectLeftPanel("activity");
  }, [view, setView]);

  const noop = useCallback(() => {}, []);
  const open_table_noop = useCallback(() => {}, []);

  const active_conn =
    open.length === 0 ? null : (open.find((c) => c.id === activeId) ?? open[0]);
  const landing = view === "home";

  return (
    <div className="bg-muted/20 flex h-full flex-col overflow-hidden border-t">
      <WebWarningBanner />
      <div className="flex min-h-0 flex-1">
        <div className="flex min-w-0 flex-1">
          {open.length === 0 ? (
            <>
              <ActivityBar
                home_active={landing}
                tables_active={
                  !landing && leftPanelOpen && leftPanelMode === "tables"
                }
                activity_active={leftPanelOpen && leftPanelMode === "activity"}
                actions_disabled
                on_home={on_home}
                on_tables={show_tables}
                on_new_table={noop}
                on_sql={noop}
                on_activity={show_activity}
              />
              <EdgePanelSlot
                open={leftPanelOpen}
                width={sidebarWidth}
                side="left"
              >
                {/* No connection open → the feed shows EVERYTHING (including
                  failed connect attempts, whose ids match no connection). */}
                <Sidebar
                  conn_id=""
                  tables={null}
                  active_table={null}
                  on_open_table={open_table_noop}
                  show_table_tools={false}
                  on_refresh={noop}
                  mode={leftPanelMode}
                />
              </EdgePanelSlot>
              <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
                <Landing showMark />
              </div>
            </>
          ) : (
            open.map((conn) => {
              const is_active = conn.id === active_conn!.id;
              return (
                <div
                  key={conn.id}
                  className={is_active ? "flex h-full w-full" : "hidden"}
                >
                  <Workspace
                    conn={conn}
                    landing={landing}
                    on_home={on_home}
                    on_tables={show_tables}
                    on_activity={show_activity}
                  />
                </div>
              );
            })
          )}
        </div>
        {!WEB && <AssistantDock />}
      </div>
      <ActionBar />
      <CommandPalette />
      <SettingsHost />
      <DisconnectDialog />
      <UpdateDialog />
      <ImportDialog />
      <TableDialogsHost />
      <CollectionPickerHost />
      <PickTableHost />
      <NotificationToast />
      {WEB && <LeaveConfirm open={leave_open} onOpenChange={set_leave_open} />}
    </div>
  );
}

/** Deployment-level warning banner — only rendered in web mode when
 *  `VITE_WEB_WARNING` is set at build time. */
function WebWarningBanner() {
  const msg = useMemo(() => {
    if (!WEB) return "";
    return (import.meta.env.VITE_WEB_WARNING as string | undefined) ?? "";
  }, []);
  if (!msg) return null;
  return (
    <div className="border-warning/40 bg-warning-light text-small text-warning-dark flex shrink-0 items-center gap-2 border-b px-4 py-1.5">
      <AlertTriangle className="size-3.5 shrink-0" />
      <span>{msg}</span>
    </div>
  );
}
