# UI Package Guidance for Codex

This workspace inherits the root guidance in [AGENTS.md](../../AGENTS.md).

## Overview

This package contains shared Svelte UI primitives and reusable UI helpers for Bolty.

Use `bun`, not `npm`, `pnpm`, or `yarn`.

## What Lives Here

- shared Svelte components and UI helpers
- cross-surface primitives used by the extension
- presentational logic that should not live in app entrypoints

## How To Run Or Check

- Build: `bun run build`
- Check: `bun run check`

Validate consuming surfaces too when a shared component changes.

## Local Constraints

- Keep components aligned with the current shadcn-svelte/Tailwind approach.
- Prefer reusable primitives over extension-page-specific layout code.
- Avoid pulling product/business logic into shared presentational components.

## How This Fits The Larger Architecture

This package supports consistent UI behavior across extension surfaces while keeping app-specific composition in the extension workspace.
