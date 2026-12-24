import { defineConfig } from 'vite';

export default defineConfig({
  build: {
    target: ['safari16', 'chrome100'],
    modulePreload: false,
  },
});
