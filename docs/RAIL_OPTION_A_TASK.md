# Drawer editor: approved Option A

Eoj selected Option A on 2026-12-08. Source: Edit drawer — one tab list per mode artifact.

Four existing mode orbs at the top select Home, Code, ACI or Bots for editing without changing the active workspace. One scroll contains tabs, two widget slots, applicable mode settings, and mode switcher placement. No category tab bar, inheritance chips or round shortcuts in drawer body. Sections and switcher placement remain shared device settings. Existing data is retained by fallback to prior device preferences. The ACI fixed row remains last in Home/Code; Group chats remains last in Bots.

## Surface Matrix

| Surface | Scope |
|---|---|
| Desktop | BUILD shared React editor and drawer |
| ai.allternit.com web + phone | BUILD shared editor, phone bottom sheet and drawer |
| m.allternit.com PWA | BUILD same React path and cache bump |
| iOS | BUILD native SwiftUI editor, stores and drawers |
| Android | BUILD native Compose editor, stores and drawers |
| Gizzi CLI/TUI | N/A terminal has no workspace drawer editor |
| Backend | N/A preferences remain device-local, no API contract change |
| Docs | BUILD guide, developer contract and dependency-map decision |

## What this can break

Dependency impact was queried against the PR branches for EditSheet.tsx, HistorySidebarView.swift and EditSheet.kt. Direct products are Desktop, web, PWA, iPhone and Android. Related features include desktop rail, mode switcher, phone rail, ACI desktop and composer. Shared graph reaches other surfaces but no account, billing or public-page contracts change.

## Verification

Review all call sites and diffs. Run documentation links and dependency-map validation. No builds, typechecks, dev servers, commits or pushes were requested in this turn. Runtime acceptance: edit each mode, reorder/remove/add a tab, choose/remove two widget slots, reopen to confirm persistence; check both themes, narrow phone, keyboard and screen-reader labels; no round shortcuts below drawer header. The build train owns compilation and runtime verification.

## Checkpoint

Implementation is prepared locally in ai-rail-option-a and platform-rail-option-a on branches based on PRs #1748 and #3838. Source review fixed all-mode editor mounting, footer access, nullable web widget slots, and ACI widget independence from tab visibility. Documentation links: 0 problems. Dependency map: valid. Both worktrees pass git diff --check. No builds, typechecks or deployments were performed. Eoj requested PR preparation after implementation. Compilation and visual acceptance remain with the build train.
