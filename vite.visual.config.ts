import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import path from "node:path";

export default defineConfig({
  root: "src/test",
  base: "./",
  plugins: [react(), tailwindcss()],
  build: {
    outDir: "../../src-tauri/target/visual-qa",
    emptyOutDir: true,
    rollupOptions: { input: path.resolve("src/test/visual.html") },
  },
});
