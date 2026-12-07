---
name: review-agent-task
description: Review and merge the result of a task from docs/refactoring-plan.md, docs/corner-view-plan.md, docs/gui-performance-plan.md, docs/recordings-panel-plan.md, docs/simplify-plan.md or docs/gui-polish-plan.md that a subagent did in its own git worktree or branch. Use after an agent reports a task (T05, T11, T40, ...) as done, before merging it into devel.
---

# Review an agent's refactoring task

An agent's report is a claim, not a result. Check the work yourself before
merging. One task at a time, in ID order.

## 1. Find the work

- Get the agent's branch or worktree path from its report (`git worktree list`, `git branch --list "refactor/*"`).
- Check the base: `git merge-base <branch> devel` must be the `devel` commit the task was started from. Agent worktrees can be created from the remote's default branch (an old release) instead of `devel`; work on such a base is useless. Tell agents to `git reset --hard <devel sha>` as their first step.
- Make sure the agent committed its work. If it only left changes in the worktree, commit them there before merging.
- `git diff devel...<branch> --stat`: which files changed.

## 2. Check the scope against the task card

Open the task card in the plan the task comes from: `docs/refactoring-plan.md`, `docs/corner-view-plan.md`, `docs/gui-performance-plan.md`, `docs/recordings-panel-plan.md`, `docs/simplify-plan.md` or `docs/gui-polish-plan.md`.

- **Files:** every changed file must be on the card's list. A file outside the list needs a clear reason (e.g. a caller of a renamed function); otherwise revert that file.
- **Steps:** every step is done, or listed as skipped in the report with a reason. Check that a skipped step really did not apply.
- **No behaviour change** unless the card says so. Read the whole diff (`git diff devel...<branch>`), not just the stat. Look for:
  - changed constants, error texts, log lines, TOML keys or field names (saved configs and `.tlr` files must still load),
  - changed control flow inside a "move only" or "split" task,
  - removed tests or weakened asserts,
  - new `unwrap`/`expect` outside tests, new `unsafe` without an accurate `// SAFETY:` comment,
  - raised thread priority (never allowed),
  - new dependencies in any `Cargo.toml` or changes to `Cargo.lock` (not allowed unless the card says so).
- **Style:** comments and docs in English, short sentences, British spelling, like the surrounding code.

## 3. Run the checks in the agent's worktree

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

All must pass. Note the number of tests: it must not go down unless the card removes tests.

## 4. Decide

- **Small problems** (a missed comment, one file out of scope, a formatting issue): fix them yourself on the branch, then run the three checks on the branch again before merging. Search the tests too for anything you remove.
- **Wrong approach or broken behaviour:** send the agent concrete findings (file, function, what is wrong, what the card asks), or redo the step yourself. Do not merge.
- **Good:** merge.

## 5. Merge

- On `devel`: `git merge --no-ff refactor/<id> -m "<id>: <card title>"`, or squash into one commit with the card title. End the message with the attribution line from the session.
- Run the three checks again on `devel` after every merge: tasks of the same phase were done separately and can clash.
- For tasks of `docs/gui-performance-plan.md` (from T38 on), also run the frame bench on `devel`, with nothing else running, and fill in the Results table of that plan: `cargo test -p tl-viewer --release --locked -- --ignored --nocapture frame_bench`. No scenario may get slower.
- For tasks of `docs/gui-polish-plan.md` (T116–T127), use the `GUI-revamp` branch everywhere this skill says `devel`: base check, diff, merge and the checks after it.
- Remove the worktree and the branch once it is merged (`git worktree remove`, `git branch -d`).

## 6. Report to the user

Per task: merged or not, what was fixed during the review, what the agent skipped and why. Point out anything that needs a manual check in the UI or in the game; the review cannot see the viewer or the overlay.
