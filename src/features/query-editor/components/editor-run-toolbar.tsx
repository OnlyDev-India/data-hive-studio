import {
  Select,
  SelectItem,
  SelectContent,
  SelectGroup,
  SelectTrigger,
  SelectValue,
  Button,
} from "@/shared/components/ui";
import {
  BookmarkPlus,
  FolderOpen,
  ListTree,
  PlayIcon,
  Save,
  Shrink,
  SpellCheck2,
  Sparkles,
  Square,
  TextAlignStart,
  Tags,
  TextSelect,
  Timer,
  Workflow,
  Blocks,
  WrapText,
} from "lucide-react";
import { DBIcons, type DbIconKind } from "@/shared/components/icons/types";
import { cn } from "@/shared/lib/utils";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@/shared/components/ui/tooltip";

/** Run control + (for Postgres/Mongo) a database picker — shared by the
 *  SQL and Mongo console bodies, rendered above the editor itself rather
 *  than in the global action bar, so which database a run targets is right
 *  next to the button that runs it. No separate schema picker: a
 *  non-default Postgres schema is named straight in the query text
 *  (`schema.table`) instead — see `schemaCompletions`'s doc comment in
 *  `sql-completions.ts` for why, and how hints still work for it.
 *
 *  Just one run button (not a separate "run at cursor" one): the gutter's
 *  per-statement play buttons (see `statement-runner.ts`) now cover running
 *  a single statement — this one only ever means "run everything" or, with
 *  an active selection, "run exactly what's selected". */
export function EditorRunToolbar({
  has_selection,
  can_run_target,
  has_text,
  on_run_target,
  on_run_all,
  running_count = 0,
  stop_pending,
  on_stop_all,
  on_explain,
  on_explain_analyze,
  on_open_in_builder,
  open_in_builder_label = "Open in aggregation builder",
  can_open_in_builder,
  db_kind,
  database,
  databases,
  on_database_change,
  on_format,
  on_compress,
  lint_enabled,
  on_toggle_lint,
  insert_labels_enabled,
  on_toggle_insert_labels,
  is_dirty,
  on_save,
  on_open,
  on_save_to_library,
  on_assistant,
  assistant_open,
  wrap,
  onToggleWrap,
}: {
  has_selection: boolean;
  can_run_target: boolean;
  has_text: boolean;
  on_run_target: () => void;
  on_run_all: () => void;
  /** Runs in flight that Stop can end. While it is above zero (and
   *  `on_stop_all` is given) the run button reads as Stop. */
  running_count?: number;
  /** Stop was pressed and the database has not confirmed yet. */
  stop_pending?: boolean;
  on_stop_all?: () => void;
  /** SQL editor only: opens a Plan tab for the selection or the statement at
   *  the cursor, without running it. Omitted = no Explain button
   *  (an engine that cannot explain yet). */
  on_explain?: () => void;
  /** Explain Analyze button, beside Explain: opens a Plan tab for the
   *  statement after running it for real timings (rolled back on PostgreSQL).
   *  Omitted = no button, for an engine that cannot analyze. */
  on_explain_analyze?: () => void;
  /** Mongo console only: the aggregate at the cursor as cards in a new
   *  aggregation builder tab. */
  on_open_in_builder?: () => void;
  open_in_builder_label?: string;
  /** Whether there is anything to open; defaults to `has_text`. */
  can_open_in_builder?: boolean;
  /** Drives the colored connection-type icon next to the database picker. */
  db_kind?: DbIconKind;
  /** Omitted entirely (both `databases` and `on_database_change` absent) =
   *  no database concept to switch (SQLite). */
  database?: string;
  databases?: string[];
  on_database_change?: (v: string) => void;
  /** SQL editor formats with `sql-formatter`; the Mongo console formats its
   *  JS shell commands with prettier's standalone (babel) parser instead —
   *  see each body's own `format_sql`/`format_script`. */
  on_format?: () => void;
  /** Collapses the query toward a single compact line — the inverse of
   *  Format. SQL editor only (see `compress-sql.ts`); the Mongo console has
   *  no equivalent. */
  on_compress?: () => void;
  lint_enabled?: boolean;
  on_toggle_lint?: () => void;
  /** SQL editor only: shows/hides the column name drawn in front of each
   *  INSERT value (see `insert-column-labels.ts`). Omitted = no toggle. */
  insert_labels_enabled?: boolean;
  on_toggle_insert_labels?: () => void;
  is_dirty?: boolean;
  on_save?: () => void;
  on_open?: () => void;
  /** Saves the selection, or the whole text, to the library. */
  on_save_to_library?: () => void;
  /** Shows or hides the AI assistant panel (desktop only, spec 0026).
   *  Omitted = no button. */
  on_assistant?: () => void;
  assistant_open?: boolean;
  wrap?: boolean;
  onToggleWrap?: () => void;
}) {
  const DbIcon = db_kind ? DBIcons[db_kind] : null;
  const stoppable = running_count > 0 && !!on_stop_all;
  return (
    <TooltipProvider delay={500}>
      <div className="bg-editor-toolbar flex shrink-0 items-center justify-between gap-2 border-b px-3 py-1">
        <div className="flex items-center">
          {stoppable ? (
            <Tooltip>
              <TooltipTrigger
                render={
                  <Button
                    variant="ghost"
                    size="sm"
                    className="hover:bg-destructive/20 text-small h-6 bg-transparent px-2"
                    disabled={stop_pending}
                    aria-label={stop_pending ? "Stopping" : "Stop"}
                    onClick={on_stop_all}
                  >
                    <Square className="text-destructive size-3.5 fill-current" />
                  </Button>
                }
              />
              <TooltipContent side="top">
                {stop_pending ? "Stopping…" : "Stop"}
              </TooltipContent>
            </Tooltip>
          ) : (
            <Tooltip>
              <TooltipTrigger
                render={
                  <Button
                    variant="ghost"
                    size="sm"
                    className="hover:bg-success/20 text-small h-6 bg-transparent px-2"
                    disabled={has_selection ? !can_run_target : !has_text}
                    title={has_selection ? "Run selected" : "Run all"}
                    onClick={has_selection ? on_run_target : on_run_all}
                  >
                    {has_selection ? (
                      <TextSelect className="text-success size-3.5" />
                    ) : (
                      <PlayIcon className="text-success size-3.5" />
                    )}
                  </Button>
                }
              />
              <TooltipContent side="top">
                {has_selection ? "Run selected" : "Run all"}
              </TooltipContent>
            </Tooltip>
          )}
          {on_explain && (
            <ToolbarIconButton
              icon={ListTree}
              label="Explain"
              color="info"
              disabled={!has_text}
              onClick={on_explain}
            />
          )}
          {on_explain_analyze && (
            <ToolbarIconButton
              icon={Timer}
              label="Explain Analyze"
              color="warning"
              disabled={!has_text}
              onClick={on_explain_analyze}
            />
          )}
          {on_open_in_builder && (
            <ToolbarIconButton
              icon={db_kind === "mongodb" ? Workflow : Blocks}
              label={open_in_builder_label}
              color="info"
              disabled={!(can_open_in_builder ?? has_text)}
              onClick={on_open_in_builder}
            />
          )}
          {on_assistant && (
            <ToolbarIconButton
              icon={Sparkles}
              label={assistant_open ? "Hide assistant" : "Assistant"}
              color="primary"
              onClick={on_assistant}
            />
          )}
          {onToggleWrap && (
            <ToolbarIconButton
              icon={WrapText}
              label={wrap ? "Word wrap on" : "Word wrap off"}
              color="info"
              onClick={onToggleWrap}
            />
          )}
          {on_format && (
            <ToolbarIconButton
              icon={TextAlignStart}
              label="Format query"
              color="info"
              disabled={!has_text}
              onClick={on_format}
            />
          )}
          {on_compress && (
            <ToolbarIconButton
              icon={Shrink}
              label="Compress query"
              color="info"
              disabled={!has_text}
              onClick={on_compress}
            />
          )}
          {on_toggle_lint && (
            <ToolbarIconButton
              icon={SpellCheck2}
              label={lint_enabled ? "Disable linting" : "Enable linting"}
              color="warning"
              active={lint_enabled}
              onClick={on_toggle_lint}
            />
          )}
          {on_toggle_insert_labels && (
            <ToolbarIconButton
              icon={Tags}
              label={
                insert_labels_enabled
                  ? "Hide INSERT column labels"
                  : "Show INSERT column labels"
              }
              color="info"
              active={insert_labels_enabled}
              onClick={on_toggle_insert_labels}
            />
          )}
          {on_open && (
            <ToolbarIconButton
              icon={FolderOpen}
              label="Open file"
              color="muted"
              onClick={on_open}
            />
          )}
          {on_save && (
            <ToolbarIconButton
              icon={Save}
              label="Save"
              color="primary"
              disabled={!is_dirty}
              onClick={on_save}
            />
          )}
          {on_save_to_library && (
            <ToolbarIconButton
              icon={BookmarkPlus}
              label="Save to library"
              color="primary"
              disabled={!has_text}
              onClick={on_save_to_library}
            />
          )}
        </div>
        <div className="flex items-center gap-0.5">
          {databases && databases.length > 0 && on_database_change && (
            <Select
              key={database}
              value={database || undefined}
              onValueChange={(v) => v && on_database_change(v)}
            >
              <SelectTrigger
                size="sm"
                className="text-small h-6! border-none dark:bg-transparent"
              >
                {DbIcon && <DbIcon className="size-4 shrink-0" />}
                <SelectValue>{() => database}</SelectValue>
              </SelectTrigger>
              <SelectContent>
                <SelectGroup>
                  {databases.map((d) => (
                    <SelectItem key={d} value={d} className="text-small">
                      {d}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          )}
        </div>
      </div>
    </TooltipProvider>
  );
}

/** Text/hover-background pair per color, so each toolbar button reads as a
 *  different kind of action at a glance instead of a row of identical green
 *  icons: info (transform) for Format, warning (flags issues) for the lint
 *  toggle, primary (the app's own "ink" accent) for Save, muted for the
 *  neutral file-system Open action. */
const TOOLBAR_ICON_COLORS = {
  info: "text-info hover:bg-info/20",
  warning: "text-warning hover:bg-warning/20",
  primary: "text-primary hover:bg-primary/10",
  muted: "text-muted-foreground hover:bg-accent",
} as const;

function ToolbarIconButton({
  icon: Icon,
  label,
  onClick,
  color,
  disabled,
  active,
}: {
  icon: typeof PlayIcon;
  label: string;
  onClick: () => void;
  color: keyof typeof TOOLBAR_ICON_COLORS;
  disabled?: boolean;
  /** Explicit off-state (the lint toggle) — falls back to muted regardless
   *  of `color`, same as a disabled control reading as neutral. */
  active?: boolean;
}) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant="ghost"
            size="sm"
            className={cn(
              "text-small h-6 bg-transparent px-2",
              active === false
                ? "text-muted-foreground hover:bg-accent"
                : `${TOOLBAR_ICON_COLORS[color]} hover:${TOOLBAR_ICON_COLORS[color]}`,
            )}
            disabled={disabled}
            onClick={onClick}
          >
            <Icon className="size-3.5" />
          </Button>
        }
      />
      <TooltipContent side="top">{label}</TooltipContent>
    </Tooltip>
  );
}
