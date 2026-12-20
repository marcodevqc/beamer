import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource-variable/geist";
import "@fontsource-variable/geist-mono";
import "./index.css";
import App from "./App.tsx";
import { ErrorBoundary } from "./components/error-boundary";
import { applyAppearance } from "./lib/appearance";
import { loadSettings } from "./lib/settings";

// Before the first paint, so the window never flashes the wrong theme.
applyAppearance(loadSettings());

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ErrorBoundary><App /></ErrorBoundary>
  </StrictMode>,
);
