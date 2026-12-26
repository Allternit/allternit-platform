import { defineConfig } from 'vitest/config';

export default defineConfig({
  test: {
    include: ['src/main/**/*.test.ts', 'src/shared/**/*.test.ts', 'tests/phone-sms-approved.test.ts'],
    environment: 'node',
    setupFiles: ['./vitest.setup.ts'],
  },
});
