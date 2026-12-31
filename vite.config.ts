import { defineConfig } from "vite";

export default defineConfig({
  server: { strictPort: true, watch: { ignored: ["**/target/**", "**/src-tauri/**"] } },
  // The content security policy only allows images served as files.
  build: { target: "esnext", assetsInlineLimit: 0 },
});
