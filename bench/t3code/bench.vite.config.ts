import react from "@vitejs/plugin-react"
import tailwindcss from "@tailwindcss/vite"
import { tanstackRouter } from "@tanstack/router-plugin/vite"
import { defineConfig } from "vite"

export default defineConfig({
  assetsInclude: ["**/*.wasm"],
  plugins: [tanstackRouter({ autoCodeSplitting: true }), react({ compiler: true }), tailwindcss()],
  define: {
    "import.meta.env.VITE_WS_URL": '""',
    "import.meta.env.VITE_HTTP_URL": '""',
    "import.meta.env.VITE_T3CODE_RELAY_URL": '""',
    "import.meta.env.VITE_CLERK_PUBLISHABLE_KEY": '""',
    "import.meta.env.VITE_CLERK_JWT_TEMPLATE": '""',
    "import.meta.env.VITE_CLERK_CLI_OAUTH_CLIENT_ID": '""',
    "import.meta.env.VITE_RELAY_OTLP_TRACES_URL": '""',
    "import.meta.env.VITE_RELAY_OTLP_TRACES_DATASET": '""',
    "import.meta.env.VITE_RELAY_OTLP_TRACES_TOKEN": '""',
    "import.meta.env.VITE_HOSTED_APP_URL": '""',
    "import.meta.env.VITE_HOSTED_APP_CHANNEL": '""',
    "import.meta.env.T3CODE_DESKTOP_UPDATE_REPOSITORY": '""',
    "import.meta.env.VITE_RELEASE_CHANNEL": '""',
    "import.meta.env.APP_VERSION": '"0.1.18"',
  },
  resolve: { tsconfigPaths: true, dedupe: ["react", "react-dom"] },
  experimental: { bundledDev: process.env.BUNDLED_DEV === "1" },
  build: { sourcemap: true, manifest: true, rolldownOptions: { input: ["index.html", "epub-preview.html"] } },
  worker: { format: "es" },
})
