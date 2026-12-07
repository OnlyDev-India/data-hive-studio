import { useEffect, useRef } from "react";
import {
  ChevronDown,
  Code,
  FileText,
  Plus,
  Sparkles,
  SplitSquareHorizontal,
  SplitSquareVertical,
  SquarePlus,
  Terminal,
  X,
} from "lucide-react";
import { Button } from "@/shared/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/shared/components/ui/dropdown-menu";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/shared/components/ui/context-menu";
import { cn } from "@/shared/lib/utils";
import { envColorKey, type ConnGuard } from "@/shared/api";
import {
  tabEquals,
  tabKey,
  tabLabel,
  tabTitle,
  useStudioStore,
  type StudioTab,
} from "@/shared/store";
import { shouldSuppressTabClick } from "../lib/use-tab-drag";
import { IconTypeMap } from "@/shared/components/icons/types";

interface TabBarProps {
  /** Id of the leaf pane this strip belongs to — stamped on each tab item
   *  (`data-tab-pane`) so the shared cross-pane drag hook can tell strips
   *  apart when several are mounted at once. */
  paneId: string;
  /** True for MongoDB connections — gates the NoSQL-only console entry.
   *  SQL editor/table creation stay visible regardless of kind (Mongo is
   *  full-featured, not SQL-restricted — see the SQL-on-Mongo work). */
  is_mongo: boolean;
  /** The connection these tabs belong to: its environment chip and lock lead
   *  the strip, and each tab takes a thin edge in the environment colour
   *  (spec 0007). Absent or plain → the strip looks as it always did. */
  conn?: ConnGuard | null;
  tabs: StudioTab[];
  active: StudioTab | null;
  /** Keys of tabs holding unapplied work — shown as a dot until hovered. */
  dirty_keys: Set<string>;
  on_select: (tab: StudioTab) => void;
  on_close: (tab: StudioTab) => void;
  /** Pointer went down on `tab` — hands off to the shared drag hook, which
   *  owns activation threshold, live reorder, and drop-zone detection. */
  on_drag_start: (tab: StudioTab, clientX: number, clientY: number) => void;
  on_close_all: () => void;
  on_close_to_left: (tab: StudioTab) => void;
  on_close_to_right: (tab: StudioTab) => void;
  on_close_others: (tab: StudioTab) => void;
  on_new_sql: () => void;
  on_new_table: () => void;
  on_new_mongo_console: () => void;
  /** Opens a local .sql file into a new SQL editor tab, seeded with its
   *  contents. */
  on_open_file: () => void;
  /** Split this pane, moving `tab` into a brand-new pane on that side. */
  on_split_right: (tab: StudioTab) => void;
  on_split_down: (tab: StudioTab) => void;
}

export function TabBar({
  paneId,
  is_mongo,
  conn,
  tabs,
  active,
  dirty_keys,
  on_select,
  on_close,
  on_drag_start,
  on_close_all,
  on_close_to_left,
  on_close_to_right,
  on_close_others,
  on_new_sql,
  on_new_table,
  on_new_mongo_console,
  on_open_file,
  on_split_right,
  on_split_down,
}: TabBarProps) {
  const on_strip_pointer_down = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest("button")) return; // close X, +, menu buttons
    const el = target.closest("[data-tab-key]");
    if (!el) return;
    const key = el.getAttribute("data-tab-key");
    const tab = tabs.find((t) => tabKey(t) === key);
    if (!tab) return;
    // Otherwise the browser's native click-drag text selection runs alongside
    // the pointer-based drag, selecting whatever grid/editor text the pointer
    // passes over while a tab is being dragged.
    e.preventDefault();
    on_drag_start(tab, e.clientX, e.clientY);
  };

  // Keeps the active tab visible whenever it changes — most importantly
  // right after opening a new one (from the command palette, "+", or a
  // dropped file): with enough tabs open the strip scrolls horizontally,
  // and a tab appended past the visible edge otherwise becomes active with
  // no visual sign it exists until the user manually scrolls to find it.
  const strip_ref = useRef<HTMLDivElement>(null);
  const active_key = active ? tabKey(active) : null;
  useEffect(() => {
    if (!active_key) return;
    const el = strip_ref.current?.querySelector(
      `[data-tab-key="${CSS.escape(active_key)}"]`,
    );
    el?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active_key]);

  return (
    <div
      ref={strip_ref}
      // The WHOLE strip (not just individual tab items) is a drop target —
      // see `hovered_strip` in `use-tab-drag.ts`, which hit-tests this
      // container's full rect first and only then looks for a specific tab
      // to insert before/after. Without it, dropping on the strip's empty
      // trailing space, or on a pane with zero tabs (nothing for the old
      // per-item hit-test to match against at all), silently did nothing.
      data-tab-strip={paneId}
      // `scroll-pr` reserves space matching the sticky +/dropdown cluster's
      // own width (see below) in `scrollIntoView`'s notion of "visible" —
      // without it, scrolling the last tab flush to the strip's true right
      // edge lands it exactly where that opaque, always-on-top cluster
      // sits, so the tab itself (its label, its close button) ends up
      // rendered underneath and hidden rather than actually in view.
      className="bg-background flex max-h-8.5 min-h-8.5 w-full shrink-0 scroll-pr-15 scrollbar-none items-center gap-1 overflow-x-auto border-b pl-1.5 [&::-webkit-scrollbar]:hidden"
      onPointerDown={on_strip_pointer_down}
      // A real drag suppresses the follow-up click so tabs don't get selected.
      onClickCapture={(e) => {
        if (shouldSuppressTabClick()) e.stopPropagation();
      }}
    >
      {tabs.map((tab, idx) => {
        const key = tabKey(tab);
        return (
          <TabItem
            key={key}
            env_color={conn ? envColorKey(conn) : null}
            pane_id={paneId}
            tab={tab}
            index={idx}
            total={tabs.length}
            active={tabEquals(tab, active)}
            dirty={dirty_keys.has(key)}
            on_select={on_select}
            on_close={on_close}
            on_close_all={on_close_all}
            on_close_to_left={on_close_to_left}
            on_close_to_right={on_close_to_right}
            on_close_others={on_close_others}
            on_split_right={on_split_right}
            on_split_down={on_split_down}
          />
        );
      })}
      {/* Drop zone past the end of the strip (append position). */}
      <div className="bg-background rounded-control sticky right-0 z-10 ml-0.5 flex h-full min-w-3 shrink-0 items-center gap-0.5">
        <Button
          variant="ghost"
          size="iconXs"
          aria-label="Open a new SQL editor"
          title="New SQL editor"
          onClick={() => on_new_sql()}
        >
          <Plus className="size-4" />
        </Button>
        <DropdownMenu>
          <DropdownMenuTrigger
            render={
              <Button
                variant="ghost"
                size="iconXs"
                aria-label="More actions"
                title="More actions"
              >
                <ChevronDown className="size-4" />
              </Button>
            }
          />
          <DropdownMenuContent align="end" className={"w-full"}>
            {/* Every handler here is wrapped in a no-arg arrow — passed
                directly, onClick would call it with the click event as the
                first argument, which for on_new_mongo_console (optional
                seedText/seedFilePath params) silently became a bogus seed
                (rendered as "[object Object]" once the editor stringified
                it) instead of a real open-console call. */}
            <DropdownMenuItem onClick={() => on_new_sql()}>
              <Code className="text-muted-foreground size-4" />
              SQL editor
            </DropdownMenuItem>
            {is_mongo && (
              <DropdownMenuItem onClick={() => on_new_mongo_console()}>
                <Terminal className="text-muted-foreground size-4" />
                NoSQL console
              </DropdownMenuItem>
            )}
            <DropdownMenuItem onClick={() => on_new_table()}>
              <SquarePlus className="text-muted-foreground size-4" />
              Create table
            </DropdownMenuItem>
            <DropdownMenuItem onClick={() => on_open_file()}>
              <FileText className="text-muted-foreground size-4" />
              Open file…
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    </div>
  );
}

function TabItem({
  pane_id,
  tab,
  env_color,
  index,
  total,
  active,
  dirty,
  on_select,
  on_close,
  on_close_all,
  on_close_to_left,
  on_close_to_right,
  on_close_others,
  on_split_right,
  on_split_down,
}: {
  pane_id: string;
  tab: StudioTab;
  /** Palette key of the connection's environment label, if it has one. */
  env_color: string | null;
  /** Strip position of this tab (0-based) and the total tab count. */
  index: number;
  total: number;
  active: boolean;
  dirty: boolean;
  on_select: (tab: StudioTab) => void;
  on_close: (tab: StudioTab) => void;
  on_close_all: () => void;
  on_close_to_left: (tab: StudioTab) => void;
  on_close_to_right: (tab: StudioTab) => void;
  on_close_others: (tab: StudioTab) => void;
  on_split_right: (tab: StudioTab) => void;
  on_split_down: (tab: StudioTab) => void;
}) {
  const key = tabKey(tab);
  const file_name = useStudioStore((s) => s.sqlTabs[key]?.file_name);
  const database = useStudioStore((s) => s.sqlTabs[key]?.database);
  const dragging = useStudioStore(
    (s) => !!s.dragTab && tabKey(s.dragTab.tab) === key,
  );
  const title = useStudioStore((s) =>
    tabTitle(
      tab,
      "conn_id" in tab ? s.open.find((c) => c.id === tab.conn_id) : undefined,
    ),
  );
  const tabTypeIcon = IconTypeMap[tab.kind];
  // The assistant runs its queries here (spec 0029 AC-12).
  const is_agent_tab =
    (tab.kind === "sql" || tab.kind === "mongo-console") &&
    !!tab.agentOwner &&
    tab.agentOwner === tab.conn_id;
  return (
    <ContextMenu>
      <ContextMenuTrigger
        render={
          <div
            role="button"
            tabIndex={0}
            data-tab-key={key}
            data-tab-index={index}
            data-tab-pane={pane_id}
            title={title}
            style={
              env_color
                ? { boxShadow: `inset 0 2px 0 var(--env-${env_color})` }
                : undefined
            }
            onClick={() => on_select(tab)}
            className={cn(
              "rounded-t-control text-body relative flex max-w-[16rem] min-w-0 shrink-0 cursor-pointer items-center gap-1.5 border-b-2 px-2.5 py-1.5 whitespace-nowrap select-none",
              active
                ? "border-primary text-foreground"
                : "text-muted-foreground hover:bg-muted/50 hover:text-foreground border-transparent",
              // While dragging, the tab itself dims and lifts like a slot.
              dragging && "ring-primary/60 opacity-30 ring-2",
            )}
          >
            {tabTypeIcon}
            <span className="max-w-56 truncate">
              {tabLabel(tab, file_name, database)}
            </span>
            {is_agent_tab && (
              <Sparkles
                aria-label="The assistant's tab"
                className="text-primary size-3 shrink-0"
              />
            )}
            {/* Dirty tabs show a dot; hovering it reveals the close X. */}
            {dirty ? (
              <span
                className="group relative -mr-1 ml-0.5 flex size-5 items-center justify-center"
                title="Unsaved changes"
              >
                <span className="absolute size-1.75 rounded-full bg-current opacity-70 transition-opacity group-hover:opacity-0" />
                <Button
                  variant="ghost"
                  size="iconXs"
                  aria-label="Close tab (unsaved changes — you will be asked)"
                  className="absolute inset-0 size-5 opacity-0 group-hover:opacity-60 hover:opacity-100!"
                  onClick={(e) => {
                    e.stopPropagation();
                    on_close(tab);
                  }}
                >
                  <X className="size-3.5" />
                </Button>
              </span>
            ) : (
              <Button
                variant="ghost"
                size="iconXs"
                aria-label="Close tab"
                className="-mr-1 ml-0.5 size-5 opacity-60 hover:opacity-100"
                onClick={(e) => {
                  e.stopPropagation();
                  on_close(tab);
                }}
              >
                <X className="size-3.5" />
              </Button>
            )}
          </div>
        }
      />
      <ContextMenuContent>
        <ContextMenuItem onClick={() => on_close(tab)}>Close</ContextMenuItem>
        {/* Contextual availability: nothing to close → nothing to click. */}
        <ContextMenuItem disabled={total <= 1} onClick={() => on_close_all()}>
          Close all
        </ContextMenuItem>
        <ContextMenuItem
          disabled={total <= 1}
          onClick={() => on_close_others(tab)}
        >
          Close others
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem
          disabled={index === 0}
          onClick={() => on_close_to_left(tab)}
        >
          Close to the left
        </ContextMenuItem>
        <ContextMenuItem
          disabled={index >= total - 1}
          onClick={() => on_close_to_right(tab)}
        >
          Close to the right
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem
          disabled={total <= 1}
          onClick={() => on_split_right(tab)}
        >
          <SplitSquareHorizontal className="text-muted-foreground size-4" />
          Split right
        </ContextMenuItem>
        <ContextMenuItem
          disabled={total <= 1}
          onClick={() => on_split_down(tab)}
        >
          <SplitSquareVertical className="text-muted-foreground size-4" />
          Split down
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
