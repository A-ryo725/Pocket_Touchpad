import { defineConfig } from 'vite';

export default defineConfig({
  build: {
    target: ['chrome105', 'safari16'],
    modulePreload: false,
  },
});
