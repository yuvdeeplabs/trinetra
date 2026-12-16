import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [
    react(),
    {
      // sample data is for the fixtures page only: an app build that pulls it in fails
      name: "no-fixtures-in-the-app",
      apply: "build",
      transform(_, id) {
        if (/[\\/]harness[\\/]/.test(id)) this.error(`fixture module in the app build: ${id}`);
      },
    },
  ],
  clearScreen: false,
  server: { port: 5173, strictPort: true, host: "127.0.0.1" },
  build: { target: "es2022" },
});
