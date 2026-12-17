import { vi } from "vitest";

/**
 * Central mock for the Tauri IPC boundary. `shared/api/client.ts` is the
 * only place `invoke()`/`Channel` are used anywhere in the app, so mocking
 * `@tauri-apps/api/core` once here covers every test that exercises it.
 *
 * Usage:
 *   vi.mock("@tauri-apps/api/core", () => mockTauriCore());
 *   import { invoke } from "@tauri-apps/api/core";
 *   (invoke as Mock).mockResolvedValueOnce({ ... });
 */
export function mockTauriCore() {
  class MockChannel<T> {
    onmessage: (payload: T) => void = () => {};
    // Real Channel serializes to an id string the backend calls back into;
    // tests don't need that plumbing, just something invoke() can accept
    // and tests can drive via `.onmessage(payload)` directly.
  }

  // Saving a connection answers with the saved entry, as Rust does: an id
  // that follows the entry through renames (spec 0032 AC-1).
  const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd !== "save_local_connection" && cmd !== "update_local_connection")
      return undefined;
    const input = (args?.input ?? {}) as { name?: string };
    const name = (args?.oldName as string | undefined) ?? input.name;
    return { ...input, id: `id-${name}` };
  });

  return {
    invoke,
    Channel: MockChannel,
  };
}
