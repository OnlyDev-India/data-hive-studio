import { describe, expect, it } from "vitest";
import type { AiAgentCommand } from "@/shared/api";
import { filterCommands } from "../slash-menu";

const cmd = (name: string): AiAgentCommand => ({
  name,
  description: "",
  source: "builtin",
  opens_screen: false,
});

describe("filterCommands", () => {
  const list = ["/clear", "/compact", "/config", "/my-config"].map(cmd);
  const names = (draft: string) =>
    filterCommands(list, draft)?.map((c) => c.name) ?? null;

  it("opens on a lone command name, starts with matches first", () => {
    expect(names("/")).toEqual(["/clear", "/compact", "/config", "/my-config"]);
    expect(names("/co")).toEqual(["/compact", "/config", "/my-config"]);
    expect(names("/CONF")).toEqual(["/config", "/my-config"]);
  });

  it("closes for plain text and once arguments start", () => {
    expect(names("hello")).toBeNull();
    expect(names("/model sonnet")).toBeNull();
    expect(names("/zzz")).toEqual([]);
  });
});
