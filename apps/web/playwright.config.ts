import { defineConfig, devices } from '@playwright/test';
export default defineConfig({
  testDir: './e2e',
  fullyParallel: false,
  workers: 1,
  use: {
    baseURL: 'http://127.0.0.1:15173',
    trace: 'retain-on-failure',
    ...devices['Desktop Chrome'],
  },
  webServer: [
    { command: 'node e2e/server.mjs', url: 'http://127.0.0.1:18089', reuseExistingServer: false },
    {
      command: 'pnpm exec vite --host 127.0.0.1 --port 15173 --strictPort',
      url: 'http://127.0.0.1:15173',
      env: { VITE_BACKEND_URL: 'http://127.0.0.1:18089' },
      reuseExistingServer: false,
    },
  ],
});
