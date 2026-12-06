# Agent guide — Cmd

Working agreement for **all** coding agents (Claude Code, Codex, Copilot, …) and human contributors
in this repository. These rules are not optional. This file is the per-repo distillation of the
house standard.

## What this is

A reimplementation of cmd.exe and COMMAND.COM in Rust (edition 2024, MSRV in `Cargo.toml`), so that
Windows batch files run unchanged on Linux, macOS and Windows. A Cargo workspace with two crates:
`crates/cmd-core` — the domain (expansion phases, phase-2 parser, interpreter, built-ins, applets),
free of any OS dependency and reaching the world only through the `Host` trait — and `crates/cmd`,
the `cmd` binary with the OS implementation of `Host` (drive mapping, case-insensitive lookup,
process spawning).

**[`docs/SPEC.md`](docs/SPEC.md) is the specification and is authoritative**; the README summarizes
it. When code and spec disagree, the spec wins unless the spec itself is being revised in the same
change; cite the relevant section in the commit body. Every behaviour the spec states gets a case in
the conformance corpus (`tests/corpus`, spec §9), recorded from cmd.exe's behaviour and checked
against the Wine oracle.

## Commits

- **Group changes semantically** — one requirement/concern per commit, with a detailed body.
- **Every subject line starts with a prefix**: `+` added · `-` removed · `*` changed · `#` bug fixed
  · `!` critical todo.
- Never start a subject with "fix"/"bugfix"/"changed"/"modified".
- **No AI traces anywhere**: no `Co-Authored-By` AI lines, no "Generated with" footers, no agent
  mentions in messages, comments, authorship, or docs. Author identity is the maintainer's own.

## The loop (always, in this order)

1. **Before committing**: `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings` and
   `cargo test --all` until green (CI runs the same on Linux, Windows and macOS). New behaviour is
   spec-first, then test-first: state the rule in `docs/SPEC.md`, add the failing corpus case or unit
   test, then make it pass. `cargo test` is the fast tier; `cargo test -- --include-ignored` runs
   everything, the Wine oracle included — run it before you push when Wine is installed.
2. **Commit** (rules above), **push** to a working branch, and open a pull request to `main`. Never
   push to `main`: the merge train is the only way in.
3. **Wait for the smoke run** (the reduced battery). Once it is green the merge train batches the
   pull request with the others, runs the full battery once on the batch and merges it — your own
   pull requests automatically, anybody else's after the owner comments `/merge`. A red full run comes
   back as a failed `train/full` status and a comment with the run link: fix and push again. A merge
   triggers the nightly (dated prerelease + GFS prune). See CONTRIBUTING.md, "The merge train".

Stable releases are **manual** (`gh workflow run release.yml`) — never cut one unless explicitly
asked.

## Tests come in two tiers

A test is in the **fast tier** unless it says otherwise — that direction, never the other, because
the fast test somebody forgets to mark would drop out silently. A test opts out with
`#[ignore = "<Category>: <why>"]`, naming one of the tiers that are slow by nature: `Slow`,
`EndToEnd`, `OsIntegration`, `ExternalInterop` (the Wine oracle), `PolyglotInterop`, `Performance`.

Opting out **defers** a test; it never skips one. The merge train's full battery runs everything
(`--include-ignored`, in `ci.yml`'s `oracle` job).

- A fast-tier test finishes in well under a second. If yours does not, make it so or mark it.
- **Changing what runs where means checking every tier still has a job that runs it.**
- A corpus case where Wine is known to differ from cmd.exe carries a `:: wine-differs: <what>` line;
  its recorded output is cmd.exe's (spec §9).

## Sourcing an implementation

Never write a format, codec, cipher or compression scheme out of your own understanding when
somebody has already got it right. Work **down** this ladder, stop at the first rung that applies,
and say in the commit body which rung you used and why the ones above it did not.

**0 — One of our own packages already owns it.** Before the ladder below, check whether a
`Hawkynt/*` package already parses or implements it. For batch files specifically, Polypiler's
batch frontend (`Polypiler.Core.Frontends.Batch`) is the sibling: grammar and corpus are meant to be
shared (spec §4, §9), so a rule found there or here belongs in both.

**1 — Licence-compatible source you can take.** MIT, BSD, Apache-2.0, LGPL, public domain: anything
this repository's LGPL-3.0-or-later can absorb. Search for it before writing anything. There are two
ways to take it and the choice is not cosmetic:

- **Depend on it** — a crate from crates.io with a compatible licence, when it is maintained and
  small enough to audit. Keep `cmd-core` free of dependencies unless there is no reasonable way
  around it: the domain crate's purity is a design property.
- **Convert it** — carry the algorithm across into this codebase properly. Converted code is *our*
  code, so every rule under "Code conventions" applies to it. A conversion that still reads like C,
  or like a decompiler's output, is not finished.

Either way, record where it came from — in `docs/SPEC.md` §10 and, for converted code, a comment at
the top of the module. Attribution is a licence term, not a courtesy.

**2 — Licence-incompatible source: use it, but not its code.** GPL where we ship LGPL, anything
proprietary, anything with no licence at all. Read it and *build material from it*: a written
specification, a set of test cases, and a third-party oracle you can run to produce expected output.
Then implement from that derived material. Do not paste it, do not transliterate it line by line,
and do not carry its file layout or its identifier names across — that is still the same copy.

**Constants are not expression.** Tables, S-boxes, magic numbers, CRC polynomials, Huffman code
tables, quantisation matrices, window and filter coefficients: copy them exactly, from whichever
source is authoritative, on every rung of this ladder. A re-derived S-box is simply a wrong S-box,
and a table somebody worked out for themselves is the defect that nothing catches until real files
arrive. Where a value is arbitrary-but-agreed, matching it *is* the specification.

**3 — Original reference material.** The specification, the standard (RFC, ITU-T, ISO, ECMA), the
academic paper, the vendor's own documentation, the format author's write-up. Prefer the normative
text over anybody's description of it; where the two disagree, the normative text wins and the
disagreement is worth a comment.

**4 — Other trusted sources.** Reverse-engineering write-ups, articles and blog posts by named
people with a track record, and long-lived project wikis that cite their evidence.

**5 — Untrusted material, by agreement only.** Forum answers, unattributed gists, wiki edits with no
provenance. Only when nothing above exists, and only where several *independent* sources agree —
majority vote, discounting the ones that plainly copied each other. Treat the result as a hypothesis
and mark it as one in the code.

Whatever rung you land on, the finished implementation is judged the same way: it must agree with an
oracle or with real files, not merely compile and look plausible. When a licence-incompatible
implementation was your oracle, keep the comparison as a test wherever it can run, and where it
cannot, commit the captured expected output with a note saying what produced it.

## Code conventions

- `rustfmt` (configured in `rustfmt.toml`) decides the layout; `clippy -D warnings` must pass. No
  `#[allow]` without a comment saying why.
- **The domain stays pure.** `cmd-core` never calls `std::fs`, `std::process`, `std::env` or the
  clock; it asks the `Host`. It speaks only Windows paths (`X:\dir`). Anything platform-specific
  belongs in `crates/cmd`.
- Name things in the spec's ubiquitous language (spec §2): phase, logical line, frame, block, FOR
  variable, success code, applet.
- Message texts printed by cmd are copied exactly (scripts match on them); do not "improve" them.
- Doc comments on public items. LF line endings, except the byte-exact corpus.
- Versions come from files, never git tags. The shared `stamp-version` action stamps each crate's
  `Cargo.toml` version with the commit count of ITS OWN folder as build metadata. The repo-level
  marker is the date: releases tag `vYYYYMMDD`, nightlies `nightly-YYYYMMDD`. This repo carries no
  `scripts/` — they live in `Hawkynt/RepositoryTemplate`.

## README & repo conventions

- Standard frame: title → grouped shields.io badges → one-line `>` blockquote → for a GUI repo one
  hero image → body → `## ❤️ Support` (Sponsors + PayPal, mirrors `.github/FUNDING.yml`) →
  `## 📜 License`. The body is a funnel: Vision and Features say what the thing is, Installation and
  Quick start get the reader running, the free band goes deeper, and what a *contributor* needs —
  dependencies, building, contributing, issues — comes last.
- **The canonical section order and the emoji vocabulary live in [`repo-readme/README.md`](https://github.com/Hawkynt/RepositoryTemplate/blob/main/repo-readme/README.md),
  and the `repo-readme` action enforces them.** One emoji means one thing, a section shared with the
  package convention carries the same name and emoji on both sides, and `## 📜 License` is the last
  heading in the file. The tables are not reproduced here for the reason given under "Sourcing an
  implementation": one stale copy is how this guide spent years asking for a brace style the code had
  never used.
- Cmd has no window: the README hero is a terminal session, `docs/hero.svg`, rendered by
  `tools/terminal-hero.py` from the real binary running `docs/demo.bat` and regenerated by
  `generate.yml`. Change the demo, never the SVG.
- License is LGPL-3.0-or-later (full `LICENSE`); no per-file license headers in `.rs` files.
- CI lives in `.github/workflows/{smoke,ci,_build,generate,nightly,release,train}.yml` and reaches
  the shared tooling through `Hawkynt/RepositoryTemplate/<action>@v1`; all workflows set
  `FORCE_JAVASCRIPT_ACTIONS_TO_NODE24`. Releases are dated `vYYYYMMDD`, nightlies `nightly-YYYYMMDD`.
