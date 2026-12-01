# CLAUDE.md

Guidance for Claude Code when working in this repository.

## Commands

```sh
cargo build --release                              # binary: target/release/jevr
cargo test --release                               # unit + integration tests
cargo clippy --release --all-targets -- -D warnings   # must stay clean
cargo fmt                                          # rustfmt
```

Runtime needs `TYPESAFE_API_KEY` exported. `JEVR_DEBUG=1` prints one stderr
line per billed network request (cache hits excluded) — the request-counting
hook for benchmarks. `JEVR_OFFLINE=1` makes a cache miss fail instead of
reaching the network (free replays; the debug line still counts the miss).

## Architecture

Three-stage pipeline, wired in `src/main.rs` (exit codes: 0 matches, 1 none, 2 error):

Interface: `jevr <QUERY> [PATH]` (see the agentic contract below).

The tool searches **two file kinds** (`walk::FileKind`, decided by extension): code and text documents (md, rst, txt, html, org, tex, ...). Every stage is lane-aware so document support can never perturb code-search behavior.

| Stage | Modules | What happens |
|---|---|---|
| 1 — candidates (local, stateless) | `walk.rs`, `expansion.rs`, `bm25.rs`, `candidates.rs` | gitignore-aware walk (code + doc extensions) → **one BM25 index per kind** (docs are wordier and would dilute the code lane's `candidate_cap` slots) → top `candidate_cap` per variant per lane, each candidate carrying its rank within its lane (no `git grep` union). Query terms are weighted in both lanes (`bm25_k3` for repeats, `title_boost` for the query's first line); the code lane adds its best 100-line window's BM25 (`window_weight`), the document lane matches Snowball stems and expands the query once from its 10 best documents (`doc_feedback_weight`). Unicode-aware code tokenizer: camelCase/snake_case subtokens + whole identifiers + path tokens. Rebuilt per invocation; nothing persisted. `--candidates <file>` bypasses the whole stage and ranks by the file's order. |
| 2 — verification (Jev, concurrent) | `windows.rs`, `verify.rs` | 100/20-line windows, ≤24 windows / ≤24 KB per request, one file per request; per-window + duplicated file-level questions averaged to cut flicker. Code files get subsystem-membership questions under a `code` state key; documents get coverage questions under a `text` key. Score = max(best window, file average). Documents keep ≥ `doc_threshold` (0.60); a code file ≥ `threshold` (0.90) is a match and brings along the code files down to `code_floor` (0.87), and with none at `threshold` the lane falls back to its best guesses (`verify::keep_gate`). Per-request failures degrade to warnings. |
| 3 — ordering (Jev, 1 request, documents only) | `rerank.rs` | Code asks nothing: kept files sort by best-window answer + whole-file answer − `code_rank_prior` (0.05) × ln(1 + Stage 1 rank). Documents get one listwise Choice over the kept files' 25-line heads ("contains" phrasing) and order by `score + doc_rank_weight (1.0) × rank_probability`, falling back to score order on failure. Both rules are measured (docs/BENCHMARKS.md §4, §14). |
| API layer | `jev/client.rs`, `jev/questions.rs`, `jev/schemas.rs` | Single HTTP choke point with a 10 s read timeout, retry (3×, 250/500/1000 ms, on transport errors/timeouts and 408/429/5xx) and the sha256-keyed response cache; question builders; hand-rolled wire mirror. |

`config.rs` holds every tunable (`deny_unknown_fields`); precedence: defaults < YAML (`--config`, else repo-root `.jevr.yaml`, else `~/.config/jevr.yaml`) < CLI flags.

## Agentic interface contract (`main.rs` args + `output.rs`)

The CLI is the product surface for coding agents; its shape was set by live
A/B observation of fresh Claude Code sessions (docs/BENCHMARKS.md §7) and
must stay grep-familiar:

- `jevr <QUERY> [PATH]` — PATH is positional (directory **or single
  file**) with `-p` as alias; agents type `tool query src/` from grep muscle
  memory. Works identically on code and document corpora.
- Default output is `path:start-end  score` (Read-ready targets); `--snippets`
  adds `N:`-prefixed lines capped at `snippet_lines` (default 25) with a
  `... N more lines (Read path:A-B for the rest)` pointer — uncapped doc
  snippets measured past agent tool-output truncation; `--json` keeps the
  full snippet and honors `top_k` like the other modes.
- When document results print, exactly one stderr line summarizes the lane
  split (`N code result(s) kept at score >= 0.87, then M document result(s)
  kept at score >= 0.60`) — live sessions read mixed sub-0.90 doc scores as
  broken filtering without it. Code-only runs stay stderr-silent.
- Results print code lane first, then documents; `top_k` and the empty-result
  fallback apply per lane, so document matches never displace, reorder, or
  fallback-suppress code matches (both failure modes were caught by parity
  A/Bs, docs/BENCHMARKS.md §6).
- Paths print prefixed with the PATH argument as given, so they open from the
  caller's cwd.
- Below-threshold fallback prints a stderr notice and exits 1 (grep-honest);
  a closed stdout pipe (`| head`) must end rendering silently, never panic —
  `output::render` maps BrokenPipe to `Ok`.
- `--help` is the primary agent documentation (observed: every fresh agent
  runs it first). Keep it example-led and free of internal jargon, and never
  re-add advice to supply `-k` variants (measured worse: 0.614 vs 0.673).

## Invariants — do not change without re-running the benchmark evidence

These values are measured operating points, not arbitrary constants. The
evidence record is `docs/BENCHMARKS.md`; the BEIR gates are reproducible via
`benchmarks/`.

- **Model is pinned** (`jev-1.13.0`): the 0.90 threshold is calibrated per model version; bumping the model silently invalidates it.
- **Request caps stay at 24 KB / 24 windows, one file per request** (`windows.rs`). Doubling the caps cut requests 2.4× but dropped a large concern's F1 0.39→0.24 in two independent runs; multi-file request packing (−15% requests) regressed SWE-bench any-gold@10 0.900→0.860 in a same-day A/B, below the 8-draw range (its Recall@1 drop 0.760→0.720 is within draw noise, docs/BENCHMARKS.md §12). Both were implemented and reverted — per-token billing means neither saves money anyway (docs/BENCHMARKS.md §5).
- **Question phrasing in `jev/questions.rs` is measured.** The concept string lives in `state`, never interpolated into `instructions` (Jev reads literally). Rewording moved dedicated-support-file scores from 0.05–0.21 to 0.84–0.87, and a 2026-10-12 re-screen of every question against alternative wordings found none better beyond draw noise (docs/BENCHMARKS.md §13). `tests/wire.rs` pins the document questions and the document rerank instruction, not the code questions.
- **Document questions and `doc_threshold` are measured too** (docs/BENCHMARKS.md §4): the code phrasing under-scores directly relevant prose below the 0.90 gate; the coverage phrasing separates 0.97–0.98 relevant vs 0.01–0.06 incidental. `doc_threshold` 0.60 is within 0.02 of peak macro-F1 on BEIR SciFact + NFCorpus (623 queries) once the empty-lane fallback is counted, and above the Noul 0.5 coin-flip floor (the kept-set curve alone peaks at 0.35–0.40, docs/BENCHMARKS.md §13). Doc windows travel under a `text` state key; changing any of this shifts cache keys and calibration.
- **Stage 1 ranking and the code order are measured lane by lane** (docs/BENCHMARKS.md §14): `title_boost` 3 and `bm25_k3` 2 in both lanes, `window_weight` 0.5 only for code, stems and `doc_feedback_weight` 0.1 only for documents (both lose gold files on code), `code_rank_prior` 0.05 (0.03 scores alike, 0.08 lower). The `git grep` union was removed: on bug reports it was 4× the requests for one SWE-bench gold file in 50. Any Stage 1 change moves the candidate sets, so every benchmark bills again.
- **The code gate has a floor, not a lower value** (docs/BENCHMARKS.md §15): code files from `code_floor` (0.87) up print only beside a file at `threshold` (0.90), so a query nothing answers at 0.90 keeps its flagged guesses (exit 1 unless a document matches). Over five draws that raises any-gold@10 0.864 → 0.900 on SWE-bench and 0.851 → 0.874 on 265 held-out tasks with no task losing a gold file from its top ten; lowering `threshold` itself to 0.87 lost one 13 times (held-out any-gold@10 0.864). `--threshold` sets all three gates, so an explicit value, even 0.90, is a plain gate.
- **Lane separation is a parity invariant**: per-kind BM25 indexes, Stage 1 ranks counted within a lane, and a per-lane fallback and order exist because shared candidate slots and a shared fallback each lost gold files in parity A/Bs (docs/BENCHMARKS.md §6). Pure-code and pure-doc corpora must behave as if the other kind did not exist.
- **Wire format is a contract**: `tests/wire.rs` replays bodies captured from the official SDK. Any request/response shape change must extend those golden tests.
- **Cache correctness is structural**: key = sha256(entire serialized body) under `~/.cache/jevr/`; file content is inside the hash so entries cannot go stale. A hit refreshes the entry's mtime at most once a day, so mtime means last use for age-based pruning (docs/GUIDE.md). Never write cache or index state into searched repositories.
- **Bare queries beat `-k` variants for BM25** (0.673 vs 0.614 macro-F1) — don't add variants to benchmark runs or examples.

## Benchmarking notes

- **SWE-bench Lite (50-sample) is the code gate** (`benchmarks/swebench.py`): Recall@1 0.780, any-gold@10 0.900, MRR 0.836 as means of 5 draws on 2026-12-01; single draws span Recall@1 0.76–0.80 with any-gold@10 0.900 in each (docs/BENCHMARKS.md §14, §15), and the v0.3.0 bundle replays 0.780/0.900/0.900/0.835 (Recall@1/any@10/all@10/MRR). The v0.2.2 pipeline, which its own bundle replays, gave 0.720/0.900/0.900/0.810 and spans Recall@1 0.70–0.76 over 8 draws (docs/BENCHMARKS.md §12). Score-affecting changes need a same-day A/B there over several draws, sharing the verification draws when only the rerank or ordering changes (protocol in docs/BENCHMARKS.md §2 and §12). Small hand-labeled benchmarks are noisy — per-concern F1 flips ±0.3 near the 0.90 threshold; never accept or reject a change on one draw.
- **Document retrieval gates: BEIR SciFact and NFCorpus** (docs/BENCHMARKS.md §3, §14): full pipeline nDCG@10 0.802 / 0.395 (0.778 / 0.363 for v0.2.2) vs published BM25 0.665 / 0.325 and best verified zero-shot rerankers 0.777 / 0.399. Reproduce with `benchmarks/` — corpora convert to one `.txt` per doc (title, blank line, text, trailing newline — this exact format keys the response cache); run per query with `--threshold 0 --top-k 10 --json`.
- Each benchmark script (`run.py` for BEIR, `swebench.py`, `rteb.py`) keeps its own response cache in `benchmarks/cache/<benchmark>/` (the replay bundles, docs/BENCHMARKS.md §11), so warm repeats are free. Run an experiment with `--offline` first: it bills nothing and counts the requests the live run would send. Move the cache aside when an independent draw is required. A cold BEIR dataset pass bills a few dollars; a cold SWE-bench pass is ~7.4k requests (47 M input tokens; ~34.6k and 200 M for v0.2.2). Each release's bundles hold that release's requests: the v0.3.0 bundles replay this pipeline, and a build with another Stage 1 asks for requests they lack.
- **docs/BENCHMARKS.md §5 records the measured dead ends** (bigger request caps, multi-file packing, extra per-doc questions, candidate depth 100, rerank draw averaging, multi-round listwise refinement, code-lane ordering by score and richer code rerank context, question rewording; from §14 and §15 a plain lower code gate, padded kept lists, other candidate caps, partial verification of long files, request-free document orders, stems or feedback on code) — re-test before re-proposing any of them.

## Repository facts

- `docs/BENCHMARKS.md` is the evidence record; append new experiment evidence there as numbered sections rather than creating new documents.
- `docs/GUIDE.md` is the contributor-facing technical reference (pipeline internals, configuration rationale, cache/cost, development invariants) — keep it consistent with the invariants above.
- `benchmarks/` holds the reproducible benchmark harnesses (BEIR, SWE-bench Lite, NanoRTEB); `skills/` + `.claude-plugin/` ship the Claude Code skill and plugin (`./install.sh`).
