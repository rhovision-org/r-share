import { defineConfig } from "@playwright/test";

// Dedicated pinned acceptance. The server must be the built artifact; the runner refuses
// to start without the RC_* pins. Port 4173 avoids the normal e2e preview on 5173.
export default defineConfig({
  testDir: "./e2e",
  testMatch: "release-candidate.spec.ts",
  timeout: 300_000,
  workers: 1,
  fullyParallel: false,
  use: { baseURL: "http://127.0.0.1:4173" },
  webServer: {
    command: "npm run preview -- --port 4173 --strictPort",
    url: "http://127.0.0.1:4173",
    reuseExistingServer: true,
  },
});
