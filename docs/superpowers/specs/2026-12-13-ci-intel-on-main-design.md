# CI: the Intel macOS leg runs on main and by hand, and only tests

Date: 2026-12-13. Agreed with the user in chat; the
"Intel only" checkbox added after.

## Why

The `macos-26-intel` leg of `ci.yml` takes 13–23 minutes, against 3–5
for `macos-26` and about 3 for Ubuntu (the last five green runs). Every
push and pull request waits on it, and it finds almost nothing the
others miss: `macos-26` covers the macOS code and Ubuntu covers x86_64.
What only it covers is the pairing: libjpeg-turbo's nasm SIMD build on
a Mac, and linking for `x86_64-apple-darwin`. The snapshot workflow
builds that target too, before anything ships.

## What changes

- The Intel leg runs on a push to `main` and on `workflow_dispatch`
  only. Branch pushes and pull requests get Ubuntu and Apple Silicon.
  A merge is still checked on Intel, where nobody waits for it.
- On Intel the job installs nasm and runs `just test`, nothing else.
  fmt and clippy give the same answer as on Apple Silicon, and the
  release build (`just build`) is the snapshot's to do. That leaves
  one compile instead of three.
- The other two legs are unchanged.
- A run started by hand has a checkbox, "Intel only", that drops the
  other two legs. That is how a pull request gets an Intel check: run CI
  by hand on its branch with the box ticked. The run tests the branch's
  head commit and its result sits on that commit (the tick in the pull
  request's commit list), but not in the pull request's own list of
  checks, which leaves out runs started by hand.

How: the `os` list of the matrix is chosen by one expression: Intel
alone when the box is ticked; all three on `main` or a run by hand; the
two others otherwise. The steps that Intel skips carry an `if` on the
leg.

## Not changed

- `snapshot.yml` still builds all three targets; it does not gain tests.
- No branch rule requires the Intel check (the default-branch ruleset
  has deletion, non-fast-forward and linear history only), so pull
  requests don't wait for a check that never starts.

## Checking it

Workflows have no local test. After the change: a branch push shows
two check jobs; `workflow_dispatch` on the branch shows three, with
Intel running only nasm and `just test`, and with "Intel only" ticked
shows Intel alone; `actionlint` passes if it is installed.
