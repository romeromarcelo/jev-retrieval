# jevr Technical Guide

How the pipeline works, what every tunable means, and which decisions are
measured invariants. The evidence behind every number cited here lives in
[BENCHMARKS.md](BENCHMARKS.md); this file explains the machinery.

## Pipeline internals

`jevr` is a three-stage pipeline (`src/main.rs` wires it; exit codes: `0`
matches, `1` none above threshold, `2` error). Stage 1 runs locally and is
free; Stage 2 calls the TypeSafe Jev API, and Stage 3 does for documents
only.

### Stage 1 — candidates (local, stateless)

- **Walk** (`walk.rs`): a gitignore-aware walk over code *and* document
  extensions (md, rst, txt, html, org, tex, ...). A skip list drops
  dependency and build-output directories — they dominate raw file counts
  while contributing zero signal to concept search. Each file gets a
  `FileKind` (code vs document) from its extension; that kind selects which
  question set verifies it downstream, because code phrasing measurably
  under-scores directly relevant prose.
- **Query variants** (`expansion.rs`): variants come from the caller (`-k`,
  repeatable, ≤4), never from Jev — Jev is System One: it selects, it does
  not generate. A stopword fallback strips interrogative filler ("where
  does...") from bare queries and keeps the query's first non-empty line as
  its title. Bare natural-language queries measure *better* than hand-picked
  variants (macro-F1 0.673 vs 0.614), so `-k` exists only for callers who
  have measured better variants for their domain.
- **BM25** (`bm25.rs`): a hand-rolled, eager, in-memory index — one per file
  kind, so wordy prose never crowds code out of the candidate slots. At repo
  scale (≤ ~6 k whole-file docs) an inverted-index engine solves problems
  jevr doesn't have: tantivy hardcodes k1/b and adds ~50 dependencies, while
  eager scoring over in-RAM counts takes microseconds. The Lucene formula
  is used because variant choice is statistically indistinguishable
  (Kamphuis et al., ECIR 2020) and its IDF cannot go negative on
  near-universal code tokens (`self`, `return`). What *does* matter for code
  retrieval is tokenization (Zhang et al., NLP4Prog 2021): the tokenizer
  emits camelCase/snake_case subtokens plus whole identifiers, and indexes
  path tokens with the content — file paths are strong signals for
  file-level localization (arXiv:2607.11046).
- **Three refinements, each in the lane where it measured** (`bm25.rs`,
  BENCHMARKS.md §14):
  - *Query weights, both lanes.* A term the query repeats c times weighs
    c·(k3+1)/(c+k3), and the title's terms weigh `title_boost` more. A
    pasted bug report names its subject first and then quotes code at
    length; in a one-line query every term gets the boost alike.
  - *Best window, code.* A file's score adds `window_weight` × the BM25 of
    its best 100-line window, so one dense region out-ranks the same terms
    scattered over a long file. Windows lie on Stage 2's 100/20 grid, cut at
    the file's last token, and their length is normalized by an estimate of
    the lane's mean window length.
  - *Stems and feedback, documents.* Prose matches on Snowball (English)
    stems of ASCII tokens. The query is then expanded once: the 10 terms
    that best tell its 10 best documents from the rest of the corpus (P(term
    | those documents) × IDF) join it with `doc_feedback_weight` of the
    total weight, and every document is rescored. Both lose gold files on
    code, where identifiers are exact, and the window term adds nothing on
    documents.
- **Ranked candidates** (`candidates.rs`): each lane keeps its top
  `candidate_cap` files per variant, and every candidate carries its rank
  within its lane into Stage 3. There is no `git grep` union: in a pasted bug
  report its comma-split pieces, such as `]`, matched most files, which made
  up most of SWE-bench's requests for one gold file in 50 (BENCHMARKS.md
  §14). Nothing is persisted; the index is rebuilt per invocation (~0.2 s
  for a 4k-file repo: files are scanned once, on every core, and only the
  document lane counts terms the query lacks). `--candidates <file>`
  bypasses the whole stage and takes its ranks from the order of the file.

### Stage 2 — verification (Jev, concurrent)

- **Windowing** (`windows.rs`): each candidate splits into overlapping
  100/20-line windows, so a match straddling one boundary lands whole inside
  the neighbor. UTF-8-safe byte chunking handles pathological
  minified/single-line files. Requests are capped at 24 windows / 24 KB, one
  file per request — the measured envelope where server latency stays
  0.3–0.8 s *regardless of batch size*, which is what makes request-level
  concurrency effective (wall time ≈ ceil(batches / concurrency) × 0.8 s;
  the default `concurrency: 32` took the heaviest benchmark query from
  12.6 s at 8 to 3.7 s).
- **Questions** (`jev/questions.rs`): code files get subsystem-membership
  questions under a `code` state key; documents get coverage questions under
  a `text` key. The phrasing is measured, not styled: membership phrasing
  with the concept referenced by backticked state path scores dedicated
  support files 0.84–0.87 where a naive interpolated question scored the
  same files 0.05–0.21; the document coverage phrasing separates 0.97–0.98
  relevant from 0.01–0.06 incidental prose. The concept string always lives
  in `state`, never inside `instructions` — Jev reads literally.
- **Scoring** (`verify.rs`): score = max(best window, whole-file average).
  A file can be relevant while no single window is; the file-level question
  rides the same request for free and is asked twice and averaged —
  identical questions return independent draws (Δ 0.01–0.03), so averaging
  cuts threshold-adjacent flicker by √2 for ~60 input tokens. Per-request
  failures degrade to warnings; a file errors out only when every one of its
  batches failed. Keep gate: documents at ≥ `doc_threshold` (0.60). A code
  file at ≥ `threshold` (0.90) is a match and brings along the code files
  down to `code_floor` (0.87); with no code file at `threshold` the lane
  falls back to its best guesses (`verify::keep_gate`).

### Stage 3 — ordering (`rerank.rs`; one Jev request, for documents)

- **Code: no request.** Kept code files sort by best-window answer +
  whole-file answer − `code_rank_prior` × ln(1 + Stage 1 rank). The gate's
  score is the larger of the two answers and ties near 1.0; their sum does
  not, and the rank prior lets the file Stage 1 preferred win what is left.
  Pooled over 315 localization queries and on the concept queries, it ranks
  the right file first more often than the listwise Choice it replaced did
  on the same verification answers (BENCHMARKS.md §14).
- **Documents: one listwise Choice** over the kept files' 25-line heads. The
  two signals are complementary: per-file Nouls calibrate keep/drop against
  the lane threshold but under-resolve order near the top, while one
  listwise Choice ranks the whole kept set in a single ~0.3 s call.
  Documents order by `score + doc_rank_weight × rank_probability`, because a
  single Choice is winner-take-all — sharp when one file holds the answer,
  poorly resolved below the winner when many documents are relevant. Falls
  back to score order on any failure. The request-free ordering measured
  below the Choice on documents, so they keep it.

### Wire format and API layer

The tool speaks raw HTTP (`jev/client.rs`) — no Rust SDK exists — through a
hand-rolled serde mirror (`jev/schemas.rs`) of the System One wire format,
captured byte-for-byte from the official Python SDK's debug logs.
`tests/wire.rs` replays those captured bodies as golden tests; any
request/response shape change must extend them. Retry policy: up to 3
retries, exponential backoff from 250 ms, on transport errors and
408/429/5xx — matching the observed ~1-in-40 transient failure rate. A 10 s
read timeout (per socket read, the official SDKs' default) turns a stalled
connection into a retried transport error instead of a hang; a stall after
the response headers fails that request without a retry.

## Configuration reference

Precedence: defaults < YAML file < CLI flags. The first file found wins: an
explicit `--config` path, then `.jevr.yaml` in the searched repo root, then
`~/.config/jevr.yaml`. Only fields present in the file are overlaid; unknown
fields are rejected (`deny_unknown_fields`).

```yaml
model: jev-1.13.0     # pinned — threshold calibration is version-specific
threshold: 0.90       # a code file with membership score ≥ this is a match
code_floor: 0.87      # beside a match, keep code files down to this score
doc_threshold: 0.60   # keep text documents with coverage score ≥ this
code_rank_prior: 0.05 # code order = window + file answers − this × ln(1 + Stage-1 rank)
doc_rank_weight: 1.0  # document order = score + this × rank_probability (0 = pure score)
candidate_cap: 30     # Stage-1 files per query variant and lane
concurrency: 32       # concurrent Stage-2 requests
empty_fallback: 3     # best-effort results when nothing clears threshold (0 = off)
top_k: 10             # output cap per result lane, all modes
snippet_lines: 25     # max printed lines per snippet in --snippets (--json uncapped)
bm25_k1: 1.2          # BM25 term-frequency saturation
bm25_b: 0.75          # BM25 length normalization
bm25_k3: 2.0          # saturation of a term's frequency in the query (0 = count once)
title_boost: 3.0      # weight added to the terms of the query's first line
window_weight: 0.5    # code: share of the best 100-line window's BM25 (0 = off)
doc_feedback_weight: 0.1  # documents: weight of the 10 feedback terms (0 = off)
cache: true           # client-side response cache
```

Why these values (all measured, `src/config.rs` carries the full rationale):

| Key | Rationale |
|---|---|
| `model` | Pinned, not `jev-latest`: threshold calibration shifts between Jev versions and would silently invalidate the 0.90 gate. |
| `threshold` | max-over-windows scoring inflates scores relative to a single whole-file judgment; the measured operating plateau is 0.85–0.92 with the optimum at 0.90. |
| `code_floor` | The right file often scores just under the gate beside a wrong one above it. Over five draws a floor of 0.87 raises any-gold@10 from 0.864 to 0.900 on SWE-bench Lite and from 0.851 to 0.874 on 265 held-out tasks without losing a task, and 20–27 % more files print. A plain 0.87 gate instead drops, from the queries nothing answers at 0.90, the guesses under 0.87 and the gold file among them: held-out any-gold@10 0.864, and 0.737 against 0.765 on the public issues (BENCHMARKS.md §15). A value above `threshold` is a plain gate. |
| `doc_threshold` | The 0.90 code gate over-rejects prose: on BEIR SciFact/NFCorpus (623 queries) it left 45–65% of queries empty. Counting the empty-lane fallback, macro-F1 is flat from 0.35 to 0.65 and 0.60 sits within 0.02 of its peak (BENCHMARKS.md §13). 0.60 keeps "more likely relevant than not" semantics above the Noul 0.5 coin-flip floor. `--threshold` overrides all three gates. |
| `code_rank_prior` | Neither the answers nor the Stage 1 rank alone orders code better than the listwise Choice did; the sum of the answers minus this prior does, without a request. 0.03 and 0.05 score alike and 0.08 lower (BENCHMARKS.md §14). |
| `doc_rank_weight` | Fusing verify score with rank probability measured +0.007 SciFact / +0.002 NFCorpus nDCG@10, flat across w ∈ [0.5, 2.0]; 1.0 is the plateau center. |
| `candidate_cap` | 20 code candidates keep Recall@1 but lose any-gold@10 and concept recall; 50 or 100 find gold on 0.6–1.9 % more queries for 1.7–3.3× the requests (BENCHMARKS.md §5, §14). Specialized document corpora gain from 100 (BENCHMARKS.md §8). |
| `concurrency` | 12.6 s at 8 → 3.7 s at 32 on the heaviest benchmark query, plateau by 32–48, no 429s observed. |
| `empty_fallback` | Out-of-envelope queries (bug reports) often score everything below threshold while still ranking the right file first — return the best few, flagged, instead of silence. |
| `snippet_lines` | Two document results measured 22 KB / 189 lines — past what agent harnesses keep before truncating tool output wholesale. 25 lines matches the rerank head size. |
| `bm25_k1`, `bm25_b` | Code-search tuning evidence puts the useful grids at k1 ∈ [0.7, 1.3], b ∈ [0.7, 1.0] (Zhang et al., NLP4Prog 2021). |
| `bm25_k3`, `title_boost` | On 565 localization queries the gold file is in the code lane's top 5 on 0.79 with them, against 0.73, and in its top 30 on 0.93 against 0.89; the title carries most of it. Boosts of 2 to 4 score alike (BENCHMARKS.md §14). |
| `window_weight` | Code only: raises the gold file to Stage 1's first place on 0.50 of those queries from 0.48, the rank the code order uses. It adds nothing on documents. |
| `doc_feedback_weight` | Documents only: BEIR NFCorpus nDCG@10 0.377 → 0.395 and SciFact 0.800 → 0.802 at 0.1. At 0.2 NanoRTEB's candidates already get worse, and on code any feedback loses gold files (BENCHMARKS.md §14). |

## Response cache and cost

Jev bills identical resent states in full — there is no server-side caching
or repeated-state discount. Responses are therefore cached client-side under
`~/.cache/jevr/` (`$XDG_CACHE_HOME` honored), keyed by
sha256(entire serialized request body). The key covers model, concept, and
window content in one hash, so entries can never go stale: any file edit
changes the windows and therefore the key. Repeated queries over unchanged
code replay byte-identical results with zero network requests (p50 0.2 s vs
2.8 s cold). Cache writes are atomic (temp + rename) and failures are
deliberately swallowed — a failed write only costs a future cache miss.
Searched repositories are never written to.

Nothing is evicted automatically. A hit refreshes the entry's modification
time (at most once a day, so repeat hits stay free of metadata writes), and
entries unused for N days can be pruned with
`find "${XDG_CACHE_HOME:-$HOME/.cache}/jevr" -name '*.json' -mtime +N -delete`.
A pruned entry costs only a re-bill if its request comes back. Entries
written by older versions keep their write time until their next hit, so
replay benchmark caches once, or choose a large N, before the first prune.
Each entry occupies at least one 4 KiB filesystem block on APFS and ext4. A
packed SQLite store would be ~14× smaller on disk, but it adds 1.9 MB to the
binary and 1.7 MB to peak memory (docs/BENCHMARKS.md §10).

Billing is per input token (output tokens are free); a cold query costs a
few cents on a code repository and a fraction of a cent on a document
corpus (BENCHMARKS.md §14), and warm repeats are free. `JEVR_DEBUG=1` prints one stderr
line per billed network request (cache hits excluded) — the request-counting
hook used by the benchmarks. `JEVR_OFFLINE=1` makes a cache miss fail
instead of reaching the network, so a replay never bills; the benchmark
harness uses it to verify a published replay bundle and to price an
experiment before running it (benchmarks/README.md). `--no-cache` disables
the cache when an independent draw is wanted despite identical inputs.

## Development invariants

These are measured operating points, not arbitrary constants — do not change
them without re-running the benchmark evidence
([BENCHMARKS.md](BENCHMARKS.md); reproduce the gates with
[../benchmarks/](../benchmarks/)):

- **The model is pinned** (`jev-1.13.0`): the 0.90 threshold is calibrated
  per model version.
- **Request caps stay at 24 KB / 24 windows, one file per request.**
  Doubling the caps cut requests 2.4× but dropped a large concern's F1
  0.39 → 0.24 twice; multi-file packing (−15% requests) regressed SWE-bench
  any-gold@10 0.900 → 0.860 in a same-day A/B, below the eight-draw range of
  BENCHMARKS.md §12. Per-token billing means neither saves
  money anyway (BENCHMARKS.md §5 records these and the other rejected
  ablations — re-test before re-proposing any of them).
- **Question phrasing and the document thresholds are measured** — changing
  any of it shifts cache keys and calibration.
- **The code gate has a floor, not a lower value** (BENCHMARKS.md §15):
  files from `code_floor` up print only beside a file at `threshold`, so a
  query nothing answers at 0.90 keeps its flagged guesses. Lowering
  `threshold` itself lost gold files on the held-out sets.
- **Stage 1's ranking and the code order are measured, lane by lane**
  (BENCHMARKS.md §14): stems and feedback only for documents, the window
  term only for code, the request-free order only for code. A Stage 1
  change moves the candidate sets, so every benchmark bills again.
- **Lane separation is a parity invariant**: per-kind BM25 indexes, Stage 1
  ranks counted within a lane, and a per-lane fallback and order exist
  because shared candidate slots and a shared fallback each lost gold files
  in parity A/Bs (BENCHMARKS.md §6). Pure-code and pure-doc corpora must
  behave as if the other kind did not exist.
- **The wire format is a contract**: extend the golden tests in
  `tests/wire.rs` with any shape change.
- **SWE-bench Lite (50-sample) is the code gate** (`benchmarks/swebench.py`):
  Recall@1 0.780 / any-gold@10 0.900 over five draws (BENCHMARKS.md §14,
  §15); the v0.3.0 bundle replays 0.780 / 0.900 and the v0.2.2 bundle that
  release's 0.720 / 0.900. Score-affecting changes need a same-day A/B
  there over several draws, since single draws span Recall@1 0.76–0.80
  (0.70–0.76 for 0.2.2, BENCHMARKS.md §12). Small
  hand-labeled benchmarks flip ±0.3 near the threshold — never accept or
  reject a change on one draw.

Verification commands:

```sh
cargo build --release
cargo test --release
cargo clippy --release --all-targets -- -D warnings
cargo fmt --check
```
