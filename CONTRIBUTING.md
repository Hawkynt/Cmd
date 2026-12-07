# Contributing

Thanks for helping improve **Cmd**. This guide covers building, testing, and the conventions
every change is expected to follow. Coding agents must also read [`AGENTS.md`](AGENTS.md).

## Prerequisites

- A stable [Rust toolchain](https://rustup.rs) at least as new as the `rust-version` in `Cargo.toml`,
  with `rustfmt` and `clippy`.
- [Wine](https://www.winehq.org) for the oracle tier (optional locally, always run by CI).

## Build

```bash
cargo build --release
```

The binary is `target/release/cmd`; copied or linked as `command` it runs the COMMAND.COM dialect.

## Test

```bash
cargo test --all                          # the fast tier: unit tests, domain tests, the corpus
cargo test --all -- --include-ignored     # everything, the Wine oracle included
```

New behaviour is spec-first and test-first: state the rule in [`docs/SPEC.md`](docs/SPEC.md), add the
failing test, then make it pass. Three kinds of test, from the inside out:

| Where | What |
| --- | --- |
| `crates/cmd-core/src/**` (`#[cfg(test)]`) | One phase or module at a time: expansion, parser, arithmetic, paths. |
| `crates/cmd-core/tests/interpreter.rs` | The interpreter against an in-memory host: behaviour without any real file, process or console. |
| `tests/corpus/*.bat` + `crates/cmd/tests/corpus.rs` | The conformance corpus: real batch files through the real binary. |

### The conformance corpus

A case is `tests/corpus/name.bat` with its expected stdout in `name.out` and, when not 0, its exit
status in `name.exit`. Each case runs in a fresh copy of the whole directory, so cases may read the
data files beside them (and `_*.bat` helpers) but must clean up what they create. The files are
byte-exact test data: `.gitattributes` and `.editorconfig` keep editors and git from touching their
whitespace and line endings.

The expected output is cmd.exe's. Record it under Wine (`wine cmd /c name.bat`), compare with ours,
and where the two differ decide which one cmd.exe agrees with. When it is not Wine, add a
`:: wine-differs: <what>` line, so the oracle skips the case and the reason stays visible. When only
older Wine versions get it wrong, use `:: wine-min: <major> (<what>)` instead: the oracle then still
checks the case wherever a new enough Wine is installed.

### The two tiers

A test belongs to the **fast tier** unless it says otherwise. That direction is deliberate: the one
test somebody forgets to mark must stay *in* the fast tier, not silently drop out of it. Opting out is
a decision somebody makes once, in the open, with `#[ignore = "<Category>: <why>"]`:

| Category | For |
|---|---|
| `Slow` | Quick in kind, expensive in practice — a large fixture, a long deadline, a wall-clock wait. |
| `EndToEnd` | Drives the built artifact or a real external tool end to end. |
| `OsIntegration` | Needs something of the host: a service, elevated rights, a display. |
| `ExternalInterop` | Checks our behaviour against a third-party implementation — the Wine oracle. |
| `PolyglotInterop` | Round-trips through another language ecosystem. |
| `Performance` | Asserts on wall-clock or throughput. Advisory only. |

**Opting out defers a test, it never skips one.** `ci.yml` runs `--include-ignored`, so everything
runs in the merge train's full battery. A fast-tier test finishes in well under a second.

## Commit conventions

- One concern per commit, with a descriptive body.
- Subject lines start with a prefix — `+` added · `-` removed · `*` changed · `#` bug fixed ·
  `!` critical todo. Never begin with "fix"/"changed"/"modified".
- Write everything as if authored by hand: no AI attribution anywhere.

## Code style

- `cargo fmt` (see `rustfmt.toml`) and `cargo clippy --all-targets -- -D warnings`.
- `crates/cmd-core` is the domain: no `std::fs`, `std::process`, `std::env` or clock calls there —
  go through the `Host` trait. It speaks Windows paths only.
- Names follow the spec's ubiquitous language (spec §2). cmd's own message texts are copied exactly.

## Continuous integration

Workflows live in `.github/workflows/`:

| Workflow | Trigger | Purpose |
|---|---|---|
| `smoke.yml` | push to a working branch; a pull request from a fork | The reduced battery, and the gate a pull request needs to board the train. Linux, fast tier, fmt, clippy, README check. Minutes. |
| `generate.yml` | push to a working branch | Builds `cmd`, renders the README terminal hero from `docs/demo.bat` (`tools/terminal-hero.py`), commits it onto the branch, then dispatches `smoke.yml` for the new head. |
| `ci.yml` | dispatched by the train on `merge-train`; called by `release.yml` | The full battery. Linux, Windows and macOS, every tier, the Wine oracle. Never on a pull request. |
| `train.yml` | a finished Smoke or CI run, a `/merge` comment, every 30 minutes | The merge train: batches the eligible pull requests, runs `ci.yml` once on the batch, merges it. |
| `_build.yml` | called by release/nightly | Shared build/pack step so both paths produce identical artifacts. |
| `nightly.yml` | after the train merges into `main` | Dated `nightly-YYYYMMDD` prerelease, GFS-pruned. |
| `release.yml` | manual dispatch | Cuts a dated `vYYYYMMDD` release with the binaries of every platform. |

### Reduced on every push, full once per batch

```
push to a working branch  ->  smoke.yml + generate.yml     reduced battery, one OS, derived files refreshed
pull request              ->  nothing new                  smoke.yml on its head is the ticket to board
merge train               ->  ci.yml on merge-train        the full battery, once for the whole batch
push to main              ->  only the train, via the merge API; then nightly.yml
```

The jobs are plain cargo invocations; the shared tooling (README check, version stamping, release
notes, nightly pruning, the merge train) comes from `Hawkynt/RepositoryTemplate/<action>@v1`.

Three properties of this split are not negotiable:

- **Every job declares `timeout-minutes`.** Without one a job inherits GitHub's six-hour default, so
  anything wedged — a hung mount, a deadlocked pump, a UI waiting on a window that never opens —
  holds a runner for six hours and queues every other job behind it. Size it at roughly twice the
  observed successful run.
- **Every tier has somewhere it runs.** An `#[ignore]`d test runs only where `--include-ignored` (or
  `--ignored`) is passed — today `ci.yml`'s `oracle` job. A tier with no job executes nowhere, and
  nothing reports that.

### The merge train

`main` takes changes only from the train. A repo's `train.yml` is a dozen lines calling
`Hawkynt/RepositoryTemplate/.github/workflows/merge-train.yml@v1`; the logic lives in
`merge-train/train.py`. Nothing runs outside GitHub.

**Boarding.** A pull request is *eligible* when all of these hold:

- it is open, not a draft, targets the default branch, and has no `train:hold` label;
- the gate workflow succeeded on its current head commit: the newest run of it on that head decides,
  whatever event made it, and a skipped run does not count. The gate is `smoke.yml`; a repo without a
  reduced tier passes `gate-workflow: ci.yml` and keeps `ci.yml` on its working-branch pushes;
- its head commit carries no failed `train/full` status (see *Failure*);
- either the repository owner or its own automation (`github-actions[bot]`) opened it from a branch
  of this repository, **or** the owner commented
  `/merge` on it after its current head was pushed. Identity is the numeric account id, never the
  login. A push after the comment voids it: the owner approves a commit, not a pull request;
- it changes nothing under `.github/workflows/`, unless the `MERGE_TRAIN_APP_ID` /
  `MERGE_TRAIN_APP_KEY` secrets are set. `GITHUB_TOKEN` may not write workflow files, so such a pull
  request gets the `merge-manually` label and waits for a human.

**Assembling.** When no train is running, the train takes the eligible pull requests oldest first
and squashes each onto `main` with `git merge-tree` — the same three-way merge GitHub's squash
performs. One that conflicts with the batch waits for the next train; one that conflicts with `main`
itself gets the `needs-rebase` label. At most `max-batch` (default 8) board. The result is pushed to
the `merge-train` branch, every boarded head gets a pending `train/full` status, and the full
workflow is dispatched on that branch. Pull requests that become eligible while a train runs wait for
the next one: that is the batching, and it needs no timer.

**Landing.** When the full run succeeds, each boarded pull request is merged through the merge API in
boarding order: squash, pinned to the tested head commit, titled with the pull request title (a `* `
prefix is added when it has none) and `(#n)`, with the pull request description as the body. Lines
naming an AI co-author or a "Generated with" footer are dropped. Before each merge its head gets a
successful `train/full` status, which is the one status the `main` ruleset requires. A pull request
that changed after boarding stops the landing there; it and those behind it ride the next train.
One GitHub refuses to merge (unsigned commits, say — `required_signatures` judges a pull request's own
commits, and a squash does not launder them) gets a failed `train/full` status and a comment with
GitHub's reason, and the landing stops there too.
Afterwards the tree of `main` is compared with the tested tree, and a mismatch is reported as a
failed check and re-tested by dispatching the full workflow on `main`. The nightly is dispatched,
because a merge made with `GITHUB_TOKEN` fires no `push` event.

**Refresh.** Documents and images on `main` must never lag behind the code. Every pull request
regenerates its own on its branch (`generate.yml` on push), but two pull requests landing together
can each be right alone and stale together. So after every landing the train dispatches the repo's
refresh workflows (`refresh-workflows`, default `generate.yml`; one the repo does not have is
skipped) on the default branch — unless everything that landed was itself a refresh, which would
loop. A refresh workflow regenerates the whole derived set and commits each file through
`commit-generated-file`, which on the default branch does not commit there: it commits onto the
`generated/refresh` branch (reset to the default branch first when that moved on), opens a pull
request labelled `generated` if none is open, and dispatches the gate on it. That pull request comes
from a branch of this repository and was opened by its own automation (`github-actions[bot]`), so it
is eligible like the owner's own and rides the next train. A file whose content is already on the
branch is not committed again, so a deterministic generator settles after one round.

**Failure.** A failed full run is re-run once (failed jobs only), because the commonest red is a
flaky runner. If it fails again:

- a train of one marks that head with a failed `train/full` status and comments the run link on the
  pull request. A new push, or `/merge` from the owner, lets it board again;
- a longer train is split: the first half boards alone as the next train, the rest rejoin the queue.
  Halving finds a culprit in log2(n) runs and lands every innocent half on the way.

**Staleness.** If `main` moved under a running train (a human merge through the ruleset bypass), the
run is cancelled and the train reassembled.

**`/merge`.** Only from the owner, only on a pull request. It approves the current head, approves any
workflow runs of a fork waiting for approval, and clears a failed `train/full` status. Anyone else's
`/merge` is ignored.

**The `main` ruleset.** Applied by `scripts/apply-ruleset.sh` to every repository with a train: no
deletion, no force push, linear history, signed commits, changes through a pull request, squash only,
and the required status `train/full`. Automation never bypasses it — `release.yml` proposes its
CHANGELOG through `commit-generated-file` like any generated file, and the train merges it. The admin
role may bypass the checks on a pull request, never on a push: that is how a `merge-manually` pull
request (one changing `.github/workflows` without the App secrets) gets merged — by hand, but still
as a pull request. Merges made through the API are signed by GitHub, so the signature rule holds.

**Security.** The full run executes the code of every boarded pull request, including a fork's the
owner approved. `ci.yml` therefore gets `contents: read` and no secrets; the train job, which holds
the write token, never executes code from a pull request — it only runs `git merge-tree` and API
calls.

Versions come from files, not git tags: the shared `stamp-version` action stamps each manifest with
its own folder's commit count, so sibling packages version independently, while the repo-level marker
is simply the date (`vYYYYMMDD` / `nightly-YYYYMMDD`). The versioning, changelog and prune scripts
live in `Hawkynt/RepositoryTemplate` and reach this repo through composite actions — there is no
`scripts/` directory here to keep in sync.

To validate workflow edits, [`actionlint`](https://github.com/rhysd/actionlint) is the recommended
linter:

```bash
actionlint .github/workflows/*.yml
```

### When the repo-README check fails

This check reads one file and generates nothing, so there is no artifact to
fetch, no SDK to match and no line endings to argue with — reproduce it in full with one command:

```bash
curl -sL https://raw.githubusercontent.com/Hawkynt/RepositoryTemplate/v1/scripts/repo-readme.mjs -o repo-readme.mjs
node repo-readme.mjs --check . --repo Hawkynt/Cmd
```

Every finding names the rule that produced it and the line it sits on, and CI reports them as
annotations on the diff. `--write` fixes the badge block; the rest are prose decisions, which is why
they are left to a person. The rules and the canonical order are in
[`repo-readme/README.md`](https://github.com/Hawkynt/RepositoryTemplate/blob/main/repo-readme/README.md).

## Releases

Stable releases are cut manually by the maintainer:

```bash
gh workflow run release.yml
```

Never cut a release unless explicitly asked.
