// The look and editor settings the assistant may read and change (spec
// 0029 AC-16). Rust holds the allowlist and checks each value; here they
// map onto the theme (React context, so the dock registers it while
// mounted) and the store's editor preferences.
import { useEffect } from "react";
import { useStudioStore } from "@/shared/store";
import { useTheme } from "@/shared/theme/theme";

type Theme = ReturnType<typeof useTheme>;

let theme: Theme | null = null;

/** Keeps the live theme reachable from app actions. */
export function useSettingsBridge() {
  const t = useTheme();
  useEffect(() => {
    theme = t;
    return () => {
      if (theme === t) theme = null;
    };
  }, [t]);
}

export function readSettings(): Record<string, string | number> {
  const s = useStudioStore.getState();
  return {
    ...(theme
      ? {
          theme: theme.mode,
          accent: theme.accent,
          font: theme.font,
          uiScale: theme.scale,
          cornerStyle: theme.cornerStyle,
        }
      : {}),
    editorFontSize: s.editorFontSize,
    sqlFormatKeywordCase: s.sqlFormatKeywordCase,
    sqlFormatIndentWidth: s.sqlFormatIndentWidth,
  };
}

/** Applies one value Rust already checked against its allowlist. */
export function writeSetting(key: string, value: unknown): string | null {
  const s = useStudioStore.getState();
  switch (key) {
    case "editorFontSize":
      s.setEditorFontSize(Number(value));
      return null;
    case "sqlFormatKeywordCase":
      s.setSqlFormatKeywordCase(value as "preserve" | "upper" | "lower");
      return null;
    case "sqlFormatIndentWidth":
      s.setSqlFormatIndentWidth(Number(value));
      return null;
  }
  if (!theme) return "The appearance settings are not ready.";
  switch (key) {
    case "theme":
      theme.setMode(value as Theme["mode"]);
      return null;
    case "accent":
      theme.setAccent(value as Theme["accent"]);
      return null;
    case "font":
      theme.setFont(value as Theme["font"]);
      return null;
    case "uiScale":
      theme.setScale(Number(value));
      return null;
    case "cornerStyle":
      theme.setCornerStyle(value as Theme["cornerStyle"]);
      return null;
    default:
      return "This setting can't be changed by the assistant";
  }
}
