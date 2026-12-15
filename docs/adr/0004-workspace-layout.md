# ADR-0004: Workspace layout and UI stack

**Status:** accepted · 2026-12-15

## Decision
- Cargo workspace: `crates/beamer-core` (all logic, no UI), `crates/beamer-cli`, `apps/desktop` (Tauri v2, depends on core). All crates `publish = false` — `beamer` on crates.io belongs to an unrelated audio framework.
- Desktop frontend: React + Vite + TypeScript + Tailwind v4 + shadcn/ui + Motion + Lucide. Dark "instrument" aesthetic.
- Tauri 2.x stable (3.x is alpha).

## Consequences
Core is testable without UI and reusable by a later Android app. The desktop app talks to core through Tauri commands and an event channel for progress.
