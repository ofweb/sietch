import { defineConfig } from "vite";

// `pnpm dev` talks to a running daemon: SIETCH_DAEMON=http://127.0.0.1:7457.
// The daemon only answers its own origin, so the proxy says it's that.
const daemon = process.env.SIETCH_DAEMON ?? "http://127.0.0.1:7457";
const proxy = {
  target: daemon,
  changeOrigin: true,
  headers: { Origin: daemon },
};
export default defineConfig({
  build: {
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
  },
  server: {
    proxy: {
      "/api/events": {
        ...proxy,
        ws: true,
      },
      "/api": proxy,
      "/login": proxy,
    },
  },
});
