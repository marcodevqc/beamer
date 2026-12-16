# Beamer desktop

The desktop app: Tauri v2 with React 19, TypeScript and Tailwind v4. The Rust side (`src-tauri/`) calls `beamer-core` and forwards progress to the UI over a Tauri channel.

```sh
pnpm install
pnpm tauri dev     # the app, with the real engine
pnpm dev           # browser preview at http://localhost:1420, with sample data
pnpm build && pnpm lint
```

The browser preview has no engine: file pickers are disabled and the network readings are sample values. `#sample-sharing` in the URL opens the sharing screen.

Screens live in `src/features/<feature>/`. `src/lib/engine.ts` wraps every engine command; the Send panel also listens for drag-and-drop through Tauri's webview API.
