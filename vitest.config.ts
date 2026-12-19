import { configDefaults, defineConfig } from "vitest/config";
import { fileURLToPath, URL } from "node:url";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// Standalone from vite.config.ts (which exports a mode-dependent function
// wired for the Tauri/rolldown production build) so tests get a plain,
// predictable transform pipeline; the `@` alias is kept identical to it.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
    globals: true,
    // scripts/release holds Bun tests (`bun test scripts/release`, app spec 0034).
    exclude: [...configDefaults.exclude, "scripts/**"],
  },
});
