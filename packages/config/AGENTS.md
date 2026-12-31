# Config Package Guidance for Codex

This workspace inherits the root guidance in [AGENTS.md](../../AGENTS.md).

## Overview

This package holds shared TypeScript and test configuration for the monorepo.

Use `bun`, not `npm`, `pnpm`, or `yarn`.

## What Lives Here

- base TS config
- library TS config
- shared Vitest config

## How To Run Or Check

This package is consumed transitively by other workspaces. Validate changes through the affected workspace checks, or run repo-level `bun run check`.

## Local Constraints

- Changes here affect multiple workspaces.
- Keep config changes minimal and intentional.
- Avoid introducing per-workspace exceptions unless absolutely necessary.

## How This Fits The Larger Architecture

This package keeps the monorepo aligned on TS and test behavior. Treat it as shared infrastructure.
