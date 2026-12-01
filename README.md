<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/romeromarcelo/jev-retrieval/main/docs/assets/wordmark-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/romeromarcelo/jev-retrieval/main/docs/assets/wordmark-light.svg">
    <img alt="Jev Retrieval (jevr)" src="https://raw.githubusercontent.com/romeromarcelo/jev-retrieval/main/docs/assets/wordmark-light.svg" width="540">
  </picture>
</p>

<p align="center">
  <b>Find files and content using Jev's calibrated decisions.</b>
</p>

<p align="center">
  <a href="https://crates.io/crates/jevr"><img src="https://img.shields.io/crates/v/jevr.svg?logo=rust&logoColor=white" alt="crates.io"></a>
  <a href="https://docs.rs/jevr"><img src="https://img.shields.io/docsrs/jevr" alt="docs.rs"></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-1.88%2B-B7410E?logo=rust&logoColor=white" alt="Rust 1.88+"></a>
  <a href="https://docs.typesafe.ai"><img src="https://img.shields.io/badge/TypeSafe-jev--1.13.0-7C3AED" alt="TypeSafe Jev"></a>
  <a href="skills/using-jevr/"><img src="https://img.shields.io/badge/Claude_Code-plugin-D97757?logo=claude&logoColor=white" alt="Claude Code plugin"></a>
  <a href="LICENSE.md"><img src="https://img.shields.io/badge/License-Apache--2.0-blue.svg" alt="License: Apache-2.0"></a>
</p>

`jevr` is a simple, lightweight, blazing-fast information-retrieval CLI built
from exactly two ingredients: a local, stateless **BM25** pass for recall,
and **[TypeSafe Jev](https://docs.typesafe.ai)** calibrated judgments for
precision. No embeddings, no vector database, no index directory, no
repository state — point it at any codebase *or* plain-text document corpus
(markdown, rst, txt, html, org, tex, ...) and ask a question.

Ask *"where is the websocket reconnect logic?"* or *"how do I configure
retry backoff?"* and get back a ranked list of files and line ranges, each
with a calibrated relevance probability — ready to open at the right spot.
That recipe puts the right file first on **78%** of SWE-bench Lite bug
reports (0.900 any-gold@10), beats published BM25 and cross-encoder
baselines on BEIR, and places **2nd of 90 models** on the HAKARI-Bench
NanoRTEB reranking leaderboard — ahead of every dedicated cross-encoder on
the board — at roughly 2 seconds and a few cents per cold query
([benchmarks](#benchmarks)).

## Demo

![Animated terminal session: three jevr queries over this repository — a code search returning ranked path:line results, a document search over docs/, and a --snippets run printing the best-matching lines of src/jev/client.rs](https://raw.githubusercontent.com/romeromarcelo/jev-retrieval/main/docs/assets/demo.gif)

Each result line is `path:start-end  score` — the line range of the
best-matching window and its calibrated 0..1 relevance score. The interface
is deliberately grep-shaped (positional query + optional positional path,
grep exit codes, `path:line` locations) so coding agents can use it from
muscle memory, without steering or instructions.

## Highlights

- **Query in plain language.** "how does crash recovery work?" beats
  guessing identifier names into `rg -i "recover|restart|resume"`.
- **Calibrated scores, not keyword hits.** Every result carries a relevance
  probability from a model built for exactly this kind of typed judgment; a
  0.97 means something, and so does a 0.31.
- **Grep-honest exit codes.** `0` matches, `1` none above threshold, `2`
  error — and a closed pipe (`| head`) ends output cleanly.
- **Code and documents in one tool**, verified by separate calibrated
  question sets so neither lane perturbs the other.
- **No repository state.** The BM25 index is rebuilt per invocation
  (~0.2 s for a 4k-file repo); responses are cached under `~/.cache/jevr/`, so
  repeated queries over unchanged code are instant and free — an agentic
  search-edit-search loop pays only for the bytes that changed.
- **Measured, not vibed.** Defaults are benchmark-derived operating points —
  [docs/BENCHMARKS.md](docs/BENCHMARKS.md) records the evidence and the
  ablations that were tested and rejected.

## Benchmarks

| Benchmark | Metric | jevr | Anchors |
|---|---|---|---|
| SWE-bench Lite, file localization (50-sample, mean of 5 draws) | Recall@1 · any-gold@10 | **0.780** · **0.900** | any-gold@10: BM25@27K 0.513 · Agentless (GPT-4o) 0.697 |
| Loc-Bench V1, Feature Request (30-sample) | any-gold@10 | 0.700 | multi-turn agent loops 0.675–0.834 (strict, full set) |
| BEIR SciFact (300 queries) | nDCG@10 | **0.802** | BM25 0.665 · BM25+CE 0.688 · best zero-shot reranker 0.777 |
| BEIR NFCorpus (323 queries) | nDCG@10 | 0.395 | BM25 0.325 · BM25+CE 0.350 · best zero-shot reranker **0.399** |
| HAKARI-Bench NanoRTEB, Reranking (14 tasks, 2,390 queries) | nDCG@10 | **0.790** | **#2 of 90 leaderboard models** — #1 is an 8B embedder at 0.811 |
| HAKARI-Bench NanoRTEB, Retrieval | nDCG@10 | 0.690 (`candidate_cap: 100`) · 0.619 (defaults) | v0.2.2 ranked #10 of 77 at cap 100 (0.678) and #19 at defaults (0.604) · BM25 0.355 |

The Loc-Bench row predates v0.3.0 and was not repeated.
The NanoRTEB leaderboard ranks were computed with v0.2.2's scores and not
recomputed for Retrieval, which v0.3.0 raised
([docs/BENCHMARKS.md §14–§15](docs/BENCHMARKS.md)); its Reranking rankings
are unchanged.

On SciFact the pipeline is past the best published zero-shot reranker
number we could verify — at ~2 s per query where those systems report
30–76 s. On NFCorpus it beats the BM25 and cross-encoder baselines and
comes within 0.004 of the LLM-reranker frontier, without reaching it.

On [HAKARI-Bench](https://huggingface.co/spaces/hakari-bench/leaderboard)
NanoRTEB — 14 specialized-domain retrieval tasks (legal, finance,
healthcare, code) scored against the public leaderboard — jevr's
verification-and-rerank stages place **second of 90 ranked models** when
every system reranks the same fixed candidates, behind only an 8B embedding
model and ahead of every dedicated cross-encoder (NanoHumanEval: gold
solution ranked first on all 158 queries). Full-corpus retrieval is bounded
by BM25 candidate recall on these vocabulary-divergent domains; a one-line
`candidate_cap: 100` config overlay lifted **13 of the 14 tasks** (mean
+0.071) and is the measured recommendation for specialized corpora —
[benchmarks/RTEB.md](benchmarks/RTEB.md) has the full story.

That placement comes with an operating profile no other model on the board
offers. Every ranked system carries corpus-side state — an embedding pass
and vector index to build and keep in sync for the dense and
late-interaction models, GPU serving for the cross-encoders — while jevr
holds **no state at all between invocations**: Stage 1 rebuilds BM25 in
memory each run, so a brand-new or just-edited corpus is searchable in
seconds with zero setup. And the client-side response cache (keyed on
request bytes, file content included, so it can never go stale) makes the
repeat-heavy shape of agentic loops nearly free: a warm re-query measured
**~0.1 s with zero billed requests**, and editing a file re-bills only the
requests whose bytes actually changed.

A single benchmark is never enough: protocols, caveats, and rejected
ablations are in [docs/BENCHMARKS.md](docs/BENCHMARKS.md), and the
SWE-bench, BEIR and NanoRTEB numbers are reproducible with the scripts and
guides in [benchmarks/](benchmarks/). The response bundles attached to the
v0.3.0 release replay them offline, without an API key: one SWE-bench draw
(Recall@1 0.780, any-gold@10 0.900) and the BEIR and NanoRTEB scores above.

## Installation

Requires Rust 1.88+ and a [TypeSafe](https://docs.typesafe.ai) API key.

```sh
cargo install jevr --locked
export TYPESAFE_API_KEY=...        # required at runtime
jevr --version
```

Or from a clone:

```sh
git clone https://github.com/romeromarcelo/jev-retrieval.git
cd jev-retrieval
cargo install --path . --locked    # or: cargo build --release
```

### Claude Code plugin

The repo ships a Claude Code skill that teaches agents to reach for `jevr`
instead of grep+glob when a search is conceptual. One command from a clone:

```sh
./install.sh        # registers the plugin marketplace and installs the skill
```

or, inside Claude Code: `/plugin marketplace add romeromarcelo/jev-retrieval`
then `/plugin install jevr@jevr`. The skill source lives in
[skills/using-jevr/](skills/using-jevr/).

## Usage

```sh
# Bare natural-language query — the recommended calling pattern
jevr "how does the system reconnect a dropped websocket?" /path/to/repo

# Scope to a subtree or a single file, grep-style
jevr "exchange fee calculation" src/arbitrage
jevr "REST report decoding" src/arbitrage/chainlink.py

# Documents work the same way — point PATH at any text corpus
jevr "how do I configure retry backoff?" docs/
jevr "termination clauses" contracts/vendor-agreement.md

# Show each file's best-matching lines, rg-style
jevr "crash recovery" --snippets

# Full verdicts as JSON (--top-k applies in every mode)
jevr "exchange fee calculation" --json

# Bring your own candidates (bypasses Stage 1 entirely)
jevr "circuit breaker" --candidates my_files.txt
```

Prefer bare queries: supplying hand-tuned `-k` keyword variants measured
*worse* than the plain question (macro-F1 0.614 vs 0.673 — see the
[technical guide](docs/GUIDE.md)).

### Output

Results are ordered by relevance. Code results print first, then document
results — each lane keeps its own threshold, ordering, and `top-k` cap. A
code file scoring ≥ 0.90 is a match, and code files down to 0.87 print with
it; documents keep ≥ 0.60. Whenever documents print, one stderr line
announces the split (e.g. `jevr: 7 code result(s) kept at score >= 0.87,
then 3 document result(s) kept at score >= 0.60`).

`--snippets` adds the best window's body with `N:`-prefixed line numbers,
capped at `snippet_lines` (default 25) per file; a cut snippet ends with a
`... N more lines (Read path:A-B for the rest)` pointer. `--json` carries the
full snippet. Paths print prefixed with the PATH argument exactly as you gave
it, so they open directly from your working directory.

When no code file reaches 0.90, or no document 0.60 (e.g. a bug report
rather than a concept), that lane's best few verdicts are still printed —
flagged with a stderr notice, and with exit code 1 when neither lane has a
match — so a calling agent can judge by score instead of getting silence.

### Flags

| Flag | Effect |
|---|---|
| `[PATH]` (positional) | Directory or file to search (default `.`) |
| `-p, --path <PATH>` | Same as the positional PATH |
| `-k, --keywords <CSV>` | Comma-keyword Stage-1 variant (repeatable, ≤4) |
| `--candidates <FILE>` | Repo-relative paths, one per line, most likely first; skips Stage 1 |
| `--threshold <F>` | Minimum relevance score to keep a file (defaults: 0.90 for a code match, which keeps code files down to 0.87, and 0.60 for docs; sets all three) |
| `--top-k <N>` | Maximum files printed per lane — code and documents separately (default 10) |
| `--model <ID>` | Jev model (default pinned `jev-1.13.0`) |
| `--config <FILE>` | Explicit YAML config file |
| `--concurrency <N>` | Concurrent verification requests (default 32) |
| `--no-cache` | Disable the response cache; every request is billed |
| `--hidden` | Include hidden files and directories |
| `--paths-only` / `--snippets` / `--json` | Output mode (mutually exclusive; default `--paths-only`) |
| `-V, --version` | Print version |

## How it works

1. **Stage 1 — candidates (local, ~0.2 s, free).** A gitignore-aware walk
   feeds one in-memory BM25 index per lane with a code-aware tokenizer. Code
   files also score by their best 100-line window; documents match on word
   stems, with one round of query feedback. Nothing is persisted.
2. **Stage 2 — verification (Jev, concurrent, ~2 s).** Every candidate is
   split into overlapping 100-line windows; each window and the whole file
   get a calibrated relevance probability from measured question phrasings.
3. **Stage 3 — ordering.** Kept code files are ordered from the answers
   Stage 2 already has and their Stage 1 rank, with no further request; a
   single listwise question (one Jev request) orders the kept documents.

The full machinery — window caps, question phrasing evidence, retry and
cache policy, per-tunable rationale — is documented in the
[technical guide](docs/GUIDE.md).

## When *not* to use jevr

- **You know the exact string.** For literal strings, regexes, or known
  symbol names, `grep`/`rg` is faster and free. The tools compose: one jevr
  query reveals the real symbol names, one grep then finds every occurrence.
- **You have no API key or budget.** Stage 2/3 call a paid network API (a
  few cents per cold query on a code repository, a fraction of a cent on a
  document corpus; warm repeats are free via the response cache under
  `~/.cache/jevr/`).
- **You need offline or air-gapped search.** Verification requires network
  access.

## Configuration

Precedence: defaults < YAML file (`--config`, else `.jevr.yaml` in the repo
root, else `~/.config/jevr.yaml`) < CLI flags. Every default is a measured
operating point; the full YAML reference with per-key rationale is in the
[technical guide](docs/GUIDE.md#configuration-reference).

## Building and testing

```sh
cargo build --release
cargo test --release
cargo clippy --release --all-targets -- -D warnings
cargo fmt --check
```

Score-affecting changes (thresholds, question phrasing, windowing, request
caps) need benchmark evidence — see the
[development invariants](docs/GUIDE.md#development-invariants) and
[docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## License

Licensed under the Apache License, Version 2.0 ([LICENSE.md](LICENSE.md) or
<http://www.apache.org/licenses/LICENSE-2.0>).

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
license, shall be licensed as above, without any additional terms or
conditions.
