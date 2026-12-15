# agent-commands

Contributor rules and Claude Code slash commands. `AGENTS.md` holds the rules, `CLAUDE.md` imports it, and `.claude/commands/` holds the slash commands.

## Files

- `AGENTS.md`: documentation, testing and commit rules, plus conventions.
- `CLAUDE.md`: `@AGENTS.md`, so Claude Code loads the same rules.
- `.claude/commands/resolve.md`: `/resolve <plan file>`.

## How it works

**`/resolve <plan file>`** works through the open questions in a plan, from most to least consequential:
- detailed questions in chat, with options, pros and cons, and a recommendation;
- quick ones in a dialog.

It writes each answer into the plan's `## Decisions` table, then commits only the plan. It never carries out the plan. Use it on:
- `docs/decisions.md`, for the project-wide open questions;
- any `docs/todo/<feature-name>-<slug>.md` that isn't ready to start ([AGENTS.md](../../AGENTS.md#todos)).

## Config / tunables

None.

## Tests

None.

## Changes

- 2026-12-13: Created. `resolve.md` was copied unchanged from the causality repo; it only assumes `AGENTS.md` and `docs/todo/`, which both exist here.
- 2026-12-13: Rule 7 points to the headless run (`--headless`) for looking at a frame without a window, instead of screenshotting the user's screen.

## Gotchas

- `/resolve` commits, so it needs the git repo (initialized 2026-12-13).
