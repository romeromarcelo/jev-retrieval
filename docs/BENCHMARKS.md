# jevr — Benchmark Evidence

Every default in `src/config.rs` is a measured operating point, not an
arbitrary constant. This document records the evidence behind those defaults
and the ablations that were tested and rejected, so that changes can be judged
against the same gates. Source-code comments that cite measurements point
here.

Model: TypeSafe Jev, pinned `jev-1.13.0`. Thresholds are calibrated per model
version; changing the model silently invalidates them.

## 1. Protocol notes

- **Billing and instrumentation.** Jev bills input tokens only (output free);
  there is no server-side caching, no repeated-state discount, and no batch
  endpoint — one state per request. `JEVR_DEBUG=1` prints one stderr line per
  billed network request (cache hits excluded), which is how request volume is
  counted below. A cold query bills $0.03–0.06 on a code repository and
  under $0.002 on a BEIR corpus (§14); a full BEIR dataset pass a few
  dollars.
- **The response cache makes repeats free.** Cache keys are
  sha256(serialized request body) under `~/.cache/jevr/`; file content is
  inside the hash, so entries cannot go stale. Warm reruns replay
  byte-identical output with 0 network requests. Clear the cache (or pass
  `--no-cache`) when an independent scoring draw is required.
- **Variance.** Jev probabilities carry ~±0.05 single-draw variance, so
  per-query F1 can flip near a threshold. Small internal benchmarks are noisy
  (identical-config macro-F1 draws spanned 0.609–0.661 in one day); the
  external gates below are the stable evidence. Never accept or reject a
  score-affecting change on a single noisy draw.

## 2. Code retrieval

### SWE-bench Lite, file localization (50-instance stratified sample)

Deterministic sample (every 6th of the id-sorted 300 instances; 11 repos),
checkout `repo@base_commit`, query = the raw problem statement, no keyword
variants — the autonomous floor on bug-report-style queries, a harder shape
than the concept queries the tool targets. Gold = non-test files touched by
the merged patch. Harness: [`benchmarks/swebench.py`](../benchmarks/swebench.py).

| Metric | jevr | Published anchors |
|---|---|---|
| Recall@1 (any gold) | 0.72 | — |
| any-gold@10 | **0.90** | BM25@27K: 0.513 |
| all-gold@10 | **0.90** | Agentless (GPT-4o): 0.697 · LocAgent (Claude-3.5, @5): ≈0.927 |
| MRR (first gold) | 0.81 | — |

Measured 2026-10-12 with the 0.2.1 pipeline (32,847 billed requests, ~660
per instance) and replayable offline (§11). The first measurement, on
2026-09-20, predates the document lane and the response cache: two runs that
day both gave 0.760 / 0.900 / 0.900 / 0.827. The code lane sent
byte-identical requests in both measurements; the difference is Jev's
draw-to-draw noise, and eight fresh draws span Recall@1 0.70–0.76 (§12).
The checkouts sit under `benchmarks/repos/`, where this repository's
`.gitignore` applies: its `debug/` rule hides two Django test templates from
the document lane, which the scores do not use.
This sample is the regression gate for score-affecting changes, run as a
same-day A/B over several draws (§12). Caveats: one 50-instance sample, Python-only repos, plausibly
in every model's training data.

The table is the 0.2.2 pipeline, which the v0.2.2 bundle replays. Stage 1
and the code-lane ordering have changed since (§14), and the code gate has
a floor (§15). The run the v0.3.0 bundle replays scores 0.780 / 0.900 /
0.900 / 0.835, and over five draws the current pipeline averages Recall@1
0.780, any-gold@10 0.900 and MRR 0.836, with 148 requests per instance
instead of 691.

### Loc-Bench V1, Feature Request category (30-instance sample)

Contamination-resistant benchmark, hardest category, same protocol (every 5th
of the id-sorted 150 feature instances; 18 repos). Anchors from the LocAgent
paper (arXiv 2503.09089, full 560-instance mixed set, strict all-gold): those
systems are multi-turn agent loops or trained code embedders.

| Metric | jevr |
|---|---|
| Recall@1 (any gold) | 0.633 |
| any-gold@10 | 0.700 |
| strict Acc@5 (all gold) | 0.467 |
| MRR | 0.667 |

A single-pass CLI sits below the multi-turn agents (0.675–0.834
strict) and far above silence. This sample was measured on the first
pipeline and not repeated after §14's changes. The `empty_fallback` default (3) exists
because of these query shapes: many bug-report runs keep nothing at the 0.90
gate while still having ranked the right file internally — returning the
best three low-confidence guesses (marked `fallback`, exit 1) lifted any-gold
recall by double digits on both external benchmarks.

## 3. Document retrieval (BEIR)

Full test splits, `--threshold 0 --top-k 10 --json`, defaults otherwise.
Corpora are converted to one `.txt` per document — title, blank line, text,
trailing newline; that exact byte format keys the response cache.
Reproduction scripts: [`benchmarks/`](../benchmarks/). Both numbers replay
offline and for free from the run's response cache (§11).

| Dataset | Queries | jevr nDCG@10 | Stage-1-only (BM25) | Published BM25 | Published BM25+CE | Best verified zero-shot reranker |
|---|---|---|---|---|---|---|
| SciFact | 300 | **0.778** | 0.671 | 0.665 | 0.688 | 0.777 |
| NFCorpus | 323 | 0.363 | 0.310 | 0.325 | 0.350 | **0.399** |

Anchors: BEIR paper Table 1 (arXiv:2104.08663) for BM25 and BM25+CE;
zero-shot reranker anchors are the best published nDCG@10 we could verify
(SciFact 0.7773; NFCorpus 0.3994). jevr beats BM25 and the cross-encoder
rerank on both sets and edges past the zero-shot frontier on SciFact —
honestly, it does **not** reach the NFCorpus frontier (0.363 vs 0.399; see
§5). Cold cost ≈31 billed requests/query at 1.8–2.2 s; the systems holding
the anchor scores report 30–76 s/query.

The table is the 0.2.2 pipeline, which the v0.2.2 bundle replays. With
stems and query feedback in the document lane's Stage 1 (§14), the full
pipeline scores 0.802 on SciFact and 0.395 on NFCorpus, which the v0.3.0
bundle replays.

The Stage-1-only column doubles as a tokenizer validation: a faithful
replication of the tokenizer + Lucene BM25 lands on the published BM25
anchors (±0.015), confirming the code-oriented tokenizer does not hurt prose.

## 4. Calibration evidence

- **Code threshold 0.90.** The pipeline scores a file as max(best window,
  whole-file average), which inflates scores relative to a single whole-file
  judgment. A sweep over captured verdicts on a 12-query hand-labeled internal
  benchmark: macro-F1 0.406 at 0.65, 0.587 at 0.85, **0.648 at 0.90**, 0.601
  at 0.92 — a stable 0.85–0.92 plateau, not a knife edge. Sweeps on the
  current pipeline kept it (§14) and put a floor of 0.87 under it: beside a
  file at 0.90, code files down to 0.87 print too (§15).
- **doc_threshold 0.60.** At the code gate 0.90, 194/300 SciFact and 144/323
  NFCorpus queries kept nothing. Counting kept sets alone, macro-F1 peaks at
  0.35–0.40 (SciFact 0.549, NFCorpus 0.177) and falls through 0.60 (0.492,
  0.162) to 0.90 (0.313, 0.111). Counting the three below-threshold guesses
  an empty lane prints, it is flat from 0.35 to 0.65, and 0.60 sits within
  0.02 of the peak while staying above the Noul 0.5 coin-flip floor (§13).
- **Question phrasing is measured.** Subsystem-membership phrasing with the
  concept referenced by backticked state path scores dedicated support files
  0.84–0.87 where a naive interpolated question scored them 0.05–0.21, with
  an unmoved negative control. The code phrasing under-scores directly
  relevant prose (0.88/0.66, below the 0.90 gate); the document coverage
  phrasing separates cleanly — relevant 0.97–0.98, incidental mention
  0.04–0.06, unrelated 0.01. `tests/wire.rs` pins the document question
  bodies and the document rerank instruction (not the code questions); any
  wording change alters cache keys and calibration. Re-screening every question
  against alternative wordings found none better beyond draw noise (§13).
- **Duplicate file-question averaging.** Identical questions in one request
  return independent draws (measured |Δ| 0.01–0.03); asking the file-level
  question twice and averaging cuts threshold-adjacent flicker by √2 for ~60
  input tokens, and recovered a benchmark concern that oscillated exactly at
  the 0.90 cut.
- **Concurrency 32.** Sweep on the heaviest benchmark query: 12.6 s at 8,
  8.9 s at 16, 3.7 s at 32, plateau by 32–48, no 429s observed.
- **Document ordering fusion (`doc_rank_weight` = 1.0).** A single listwise
  Choice is winner-take-all: sharp when one file holds the answer,
  under-resolved below the winner when many are relevant. Ordering documents
  by `score + w × rank_probability` measured +0.007 SciFact nDCG@10 and
  +0.002 NFCorpus, flat across w ∈ [0.5, 2.0]; w = 1.0 is the plateau center.
  The code lane asks no rerank: it orders by its verification answers and
  Stage 1 rank (§14), with or without documents present.

## 5. Ablations tested and rejected

Each of these was measured and rejected, and reverted where it had been
implemented. Re-test before re-proposing any of them.

- **Doubling request caps to 48 KB / 48 windows** cut requests 2.4× but
  dropped the largest concern's F1 0.39 → 0.24 in two independent runs
  (large-state dilution). The 24 KB / 24-window cap is an accuracy operating
  point, not a transport limit.
- **Multi-file request packing** (several files per request) saved 15% of
  requests but regressed SWE-bench any-gold@10 0.900 → 0.860 in a same-day
  A/B, below the eight-draw range of §12 (its Recall@1 drop, 0.760 → 0.720,
  is within draw noise): irrelevant co-packed content acts as a distractor. Per-token billing means
  packing saves no money anyway.
- **`-k` keyword variants for BM25** measure worse than bare queries
  (macro-F1 0.614 vs 0.673): per-variant top-30 unions dilute precision. The
  flag remains for recall emergencies but is deliberately de-emphasized in
  `--help` (an earlier help text recommending variants made every fresh agent
  session pile them on).
- **Richer per-doc questions** (graded Score, topic Noul, usefulness Noul,
  and combinations): the production score's pairwise concordance (0.806) beat
  every added signal and every combination on a stratified 72-pair probe.
- **Candidate depth 100** raises the oracle ceiling but realized only
  +0.011–0.014 nDCG on subsets: the judge's false-positive tail
  (P(relevant | score ≥ 0.9) = 0.54 on NFCorpus grade-0 docs) contaminates in
  proportion, the 100-option rerank request fails outright, and cost is 3.3×.
- **Rerank draw averaging** (4× Choice per request): ±0.004, within noise.
- **Code-lane ordering and rerank context** (ordering code by verification
  score or by the document lane's fusion; showing the rerank each file's
  best verification window): score order wins on bug reports but loses on
  concept queries, and no variant won both (§12). §14 found an order that
  does, the sum of a file's two answers with a Stage 1 rank prior, and it
  replaced the code rerank.
- **A plain lower code gate** (§14, §15: a floor under the gate was adopted
  instead), **padded kept lists, another candidate cap, partial
  verification of long files, request-free document orders, and stems or
  query feedback on code** (§14).
- **Question rewording** (alternative wordings for the document and code
  verification questions and for both rerank Choices, and means of
  production with an alternative): measured without being implemented. No
  wording beat production on both benchmarks of its lane by more than two
  production draws differ (§13).
- **Multi-round listwise refinement** (sliding windows, disjoint tournaments,
  pairwise duels, gated deep insertion, permutation-shuffled draws — the
  mechanisms behind the NFCorpus anchor systems): every mechanism measured
  flat or negative within a ≤5 s/query budget. Deep entrants (BM25 rank
  31–100) that cleared the gates had relevance precision 0.00 on SciFact and
  0.17–0.33 on NFCorpus. Assessment: NFCorpus ~0.399 is unreachable for this
  pipeline zero-shot with the pinned judge; the systems that reach ~0.397+
  are either distillation-trained or pay 60–76 s/query. (§14 reached 0.395
  from the other side, with better candidates.)
- **Cheaper question text and content-anchored windows** were measured
  without being implemented (§10). Neither saves more than fractions of a
  cent per query, and both would change calibrated behavior.
- **A packed SQLite response cache** was prototyped (§10). It shrinks the
  cache's disk use 13.75× but adds 1.7 MB of peak memory and 1.9 MB of binary.

## 6. Lane separation evidence

Sharing state between the code and document lanes lost gold files three
distinct ways in parity A/Bs on mixed corpora, each fixed structurally:

1. **Stage-1 dilution** — wordy documents crowded code out of a shared BM25
   index's `candidate_cap` slots; several instances lost their gold file
   entirely. Fix: one BM25 index per file kind.
2. **top_k displacement** — kept documents pushed code results out of a
   single printed window. Fix: per-lane top_k, code prints first.
3. **Fallback suppression** — kept documents silenced the code lane's
   below-threshold guesses. Fix: per-lane fallback and stderr notices.

Final parity: code-lane outputs byte-identical between the pre-documents and
lane-separated binaries on every gate (shared response cache proving request
bodies unchanged), with documents strictly appended.

## 7. Interface evidence (live agent sessions)

The CLI surface was shaped by observing fresh, unsteered Claude Code sessions
using the tool with no documentation beyond `--help`:

- Every session ran `--help` first — the help text is the de-facto
  documentation and is treated as part of the measured configuration.
- Grep muscle memory expects `tool query path/`: the positional `[PATH]`
  argument took adoption from 0% to 100%.
- The default output became `path:start-end  score` because agents needed
  Read-ready targets, and the previously printed rank-probability column was
  never used.
- Sub-threshold fallback results printed indistinguishably from real matches
  caused an agent to quote 0.45-scoring guesses as findings — hence the
  stderr notice and exit 1.
- Two uncapped document snippets measured 22 KB — past agent-harness
  tool-output truncation — hence the 25-line snippet cap with an explicit
  `Read path:A-B` continuation pointer.
- Mixed sub-0.90 document scores after 0.9x code scores read as broken
  filtering — hence the one-line stderr lane summary whenever documents
  print.
- `--snippets | head` used to panic on EPIPE; BrokenPipe now ends rendering
  silently.

After the redesign, logged sessions showed first-try-valid invocations,
unprompted iterative narrowing (repo → subtree → file) and threshold probing,
and exit 1 correctly interpreted as "no confident match" — never as tool
failure.

## 8. External leaderboard: HAKARI-Bench NanoRTEB

Run 2026-09-23 against the [HAKARI-Bench](https://github.com/hakari-bench/hakari-bench)
NanoRTEB benchmark — 14 English specialized-domain tasks (legal, finance,
healthcare, code), 2,390 judged queries per mode, corpora of 82–10,000
documents — and compared against the public
[leaderboard](https://huggingface.co/spaces/hakari-bench/leaderboard)
(database snapshot of the same date; 77 ranked models in Retrieval mode, 90
in Reranking). Protocol, per-task scores, and the replication guide are in
[`benchmarks/RTEB.md`](../benchmarks/RTEB.md); the leaderboard's Borda/pool
rules were validated to exact equality against its published tables before
inserting jevr. All qrels graded, nDCG@10, single draw. HAKARI's own scorer
counts every judged document as relevance 1; only NanoCUREv1 has graded
qrels, and scored that way jevr's means rise by 0.002–0.004.

| Run | Mean nDCG@10 | Borda | Leaderboard rank |
|---|---|---|---|
| Reranking (fixed RRF top-100 candidates) | **0.790** | 95.1 | **#2 of 90** |
| Retrieval, defaults (`candidate_cap` 30) | 0.604 | 69.5 | #19 of 77 |
| Retrieval, `candidate_cap: 100` overlay | 0.678 | 82.8 | #10 of 77 |

The table is the 0.2.2 pipeline. §14's Stage 1 changes raise Retrieval to
0.619 at defaults and to 0.690 with the `candidate_cap: 100` overlay (§15;
ranks not recomputed) and leave Reranking byte-identical. The findings
below cite the 0.2.2 runs; with §14's candidates the deeper pool lifts 13 of
the 14 tasks, by 0.071 on average.

Three findings:

- **Verification + rerank is near the top of the field when recall is not
  the constraint.** In Reranking mode jevr sits second only to an 8B
  embedding model (Nemotron-3-Embed-8B, 0.811), ahead of every dedicated
  cross-encoder on the board; NanoHumanEval reaches 1.000 with the gold
  solution ranked first on all 158 queries (verified against the raw
  rankings, not a scoring artifact).
- **Full-corpus mode is bounded by Stage-1 lexical recall on these domains.**
  NanoApps (8,754 code documents, problem-statement queries) scores 0.090 at
  defaults vs 0.994 with oracle-quality candidates — the verifier is fine,
  BM25's top-30 misses the gold. Raising `candidate_cap` to 100 improved
  **all 14 tasks** (mean +0.073; largest where lexical overlap is worst:
  AILAStatutes +0.225, HumanEval +0.126, MBPP +0.118) and moved jevr from
  #19 to #10.
- **The §5 candidate-depth rejection is workload-dependent, and the default
  stands.** On BEIR, depth 100 realized only +0.011–0.014 because BM25's
  top 30 already contained the gold; on NanoRTEB the same change buys
  +0.073 because it often does not. The deeper pool costs ~3.3× requests
  and stays behind the fixed-candidate ceiling (0.678 vs 0.790), so
  `candidate_cap` stays 30 by default — changing it would also need the §2
  code gates — and `candidate_cap: 100` via `--config` is the measured
  recommendation for specialized corpora where query and document
  vocabularies diverge (statutes, canonical code solutions, clinical text).
- **jevr is the only stateless system on the board.** Every ranked model
  carries corpus-side state before it can answer its first query: dense and
  late-interaction models embed the entire corpus into a vector index that
  must be rebuilt or resynced on every corpus change, and cross-encoders
  need GPU serving plus an upstream retriever. jevr's Stage 1 rebuilds BM25
  in memory per invocation and nothing is ever written into the searched
  corpus — a fresh or freshly edited corpus is searchable immediately. Cold
  latency stayed in the interactive band throughout: 2.9 s / 104 billed
  requests on the heaviest task's pilot query (NanoAILACasedocs, 223 KB
  documents), 1.8–2.2 s typical (§3).

Latency and caching, measured during these runs: a warm repeat of a
NanoDS1000 query (997-document corpus) replayed byte-identically in
**0.1 s with 0 billed requests** — the sha256(request-body) cache embeds
file content, so entries can never go stale and an agentic
search-edit-search loop re-bills only requests whose input bytes changed.
The same mechanism made the cap-100 re-run incremental: a byte-identical
corpus rebuild replayed all shared verification requests free and billed
only the newly admitted candidate slots. A fully cold two-mode pass is
roughly 300K requests.

## 9. Latency and memory (byte-identical output)

Measured 2026-10-11 on an Apple M3 Max (14 cores). The main corpus is a
shallow clone of Django: 4,140 searchable files, 27 MB, 3.6 M tokens, mixed
code and documents. "Warm" means a full cache replay. Medians of 5 runs.

| Stage 1 on Django | Before | After |
|---|---|---|
| Walk | 100 ms | 83 ms (133 ms while `git grep` runs alongside) |
| BM25 build + top | 550 ms | 55 ms |
| `git grep` (on the critical path) | 175 ms | ≈1 ms left to wait (runs during walk + BM25) |
| Stage 1 total | 826 ms | 190 ms |
| BM25 index peak RSS | 36.7 MB | 14.0 MB |

What changed in Stage 1:

- **BM25 postings cover only the query terms.** Every token still counts
  toward document length, and `top()` is unchanged. The old index held
  postings for the whole vocabulary, which no query ever reads.
- **The tokenizer allocates nothing per token.** It works on byte offsets,
  and ASCII lowercasing reuses one buffer.
- **Files are read and tokenized on every core,** then merged in walk order.
- **The walk uses the entry's `readdir` type** instead of a `stat` per entry.
- **`git grep` starts before the walk, on a background thread,** with
  pathspecs limiting it to searchable extensions. Any other hit would be
  dropped by the walked-set filter anyway. On repos that track large
  non-source files, those pathspecs also removed most of the `git grep`
  child's memory.

| Warm query | Latency before → after | Peak footprint (jevr) | Peak RSS incl. `git grep` |
|---|---|---|---|
| Django, mixed, `--json` | 0.86 → 0.20 s | 29.4 → 11.0 MB | 68.3 → 19.2 MB |
| Django `docs/`, documents only | 0.20 → 0.05 s | 14.0 → 7.8 MB | 33.2 → 16.0 MB |
| tsai-rs (403 files) | 0.16 → 0.03 s | 8.3 → 6.1 MB | 117.5 → 14.3 MB |
| this repo (41 files) | 0.05 → 0.04 s | 5.2 → 4.4 MB | 13.2 → 12.6 MB |

**Concurrent lane reranks.** The rerank-only cold cost of a mixed-corpus
query dropped from 0.68 s to 0.42 s (6 interleaved runs each, ranges
disjoint). The A/B deleted only the cached Choice responses, so each run
billed exactly the 2 rerank requests in both versions.

**Exactness evidence.**

- **Tokenizer:** identical token streams against the previous tokenizer on
  4,927 files (5.1 M tokens) and on 300 k Unicode fuzz strings (final sigma,
  İ, K, combining marks, non-ASCII digits).
- **Rankings:** identical full uncapped `top()` rankings for 2,138 query
  variants, both serial and parallel builds.
- **`git grep`:** identical walked-filtered hits in 324 comparisons, including
  subdirectory roots and option-like or regex keywords.
- **Walk:** identical output on edge-case trees (symlinks named like skipped
  directories, skip-named or symlinked roots).
- **End to end:** byte-identical stdout, stderr and exit codes on 8 queries
  across every output mode, lane mix, `-k`, single-file and `--no-grep-union`.
  The replay used a warm cache and an invalid API key and made 0 network
  requests, which proves every request body and cache key is unchanged.

**Measured and not adopted.**

- **Full LTO with `codegen-units = 1`:** 0.9 MB lower RSS (−7%) and a
  2.1 MB smaller binary, but incremental `cargo test --release` rose from
  2.6 s to 24.8 s.
- **Thin LTO:** no gain.
- **Parallel walk:** −15 ms only, and it changes how walk errors propagate.
- **The unused rustls stack was removed instead.** It was compiled in but
  never selected, because reqwest chooses native-tls whenever its default TLS
  feature is on. The binary is 21% smaller and TLS behavior is unchanged.
- **Switching the TLS backend:** measured with a cold burst of 32 concurrent
  requests and with client construction time. native-tls stays.
  - HTTP/2, via native-tls ALPN or rustls, did not lower latency: medians of
    464–493 ms for all four setups, with overlapping ranges.
  - rustls with its bundled Mozilla roots peaked about 3 MB lower, but it
    ignores the OS trust store, so corporate TLS-inspection CAs would fail.
  - rustls with OS roots takes 119 ms to build the client on every
    invocation, against 3 ms for native-tls.

## 10. Token, re-billing, timeout and cache suggestions

Four suggestions were tested on 2026-10-11 for $0.06 of API usage in total.
Two changes were adopted: an HTTP read timeout, and refreshing a cache
entry's modification time on a hit so that pruning by age is safe. Token counts come from the responses'
`usage.input_tokens`, which was identical across repeated requests. "Free"
means a cache replay with an invalid API key and 0 network requests.

### Shorter question text: not adopted

Billed input tokens per question, measured by adding and removing questions
over a fixed state:

| Billed item | Code lane | Document lane |
|---|---|---|
| Window question (instruction and criteria) | 114 | 109 |
| ... of which the criteria | 59 | 55 |
| File question (asked twice per request) | 93 | 89 |
| Question key | 0 (keys are not billed) | 0 |
| State `id` field, per window | 10 | 10 |

- **Share of the bill.** Question text is 19% of a 1-window code request
  (3.5 KB window), 12% of a full 6-window code request (7,054 tokens), 29% of
  a typical BEIR document request and 38% of a 0.5 KB document. Across the 487k verification responses in the author's
  cache, it is 17.2% of 1.0 B billed tokens: 8.2% for window questions and
  9.0% for the file-question pair.
- **Shorter instructions** save at most about 2% of tokens, and dropping the
  state `id` field less than 1.3%. Neither justifies invalidating every
  cached response.
- **Dropping the file-question pair** from 1-window requests would save about
  18% of their tokens but changes results. Replayed over 388k cached 1-window
  responses, it loses 6.9% of the files kept at the 0.90 code threshold and
  18.8% at the 0.60 document threshold. Choosing one file question instead of
  the other flips only 0.05% and 0.31% of decisions.
- **Dropping the criteria in the document lane** would save about 17% of a
  BEIR document request. It failed a paired screen of 549 BEIR (query,
  document) pairs taken from the baseline top-10, where each request carried
  the production questions, an identical copy of them (the draw-noise floor)
  and the criteria-free set:
  - The criteria-free score moved 0.061 on average, against 0.006 for the
    copy. It rose by 0.059 on average, more for non-relevant documents.
  - It agreed with production at the 0.60 threshold 94.5% of the time,
    against 99.8% for the copy, and kept 11% more documents.
  - Pooled AUC changed by −0.0065 (95% CI −0.015 to +0.002).

  The criteria carry the document threshold's calibration. In the code lane
  the same change would save 6.7% of a 6-window request and 11.4% of a
  1-window one. It was not screened there, because the code criteria spell
  out the "dedicated supporting code" boundary behind the measured phrasing
  (§4).

### Content-anchored windows: not adopted

The concern was that windows sit at fixed line offsets, so one inserted line
re-bills the whole file. A simulation with jevr's own windowing code replayed
1,813 file edits from the last 200 commits of four repositories (this one,
tsai-rs, cross-market-arb and Django), without API calls.

- An edit re-bills 80% of the edited file's cold cost, and 100% for files
  that fit in one request (38% of edits). The concern is real.
- A scheme that re-billed only the windows touching changed lines would cut
  those bytes by 78%. In money this is about 16k tokens per edited file:
  $0.0007 on average, $0.0002 median, $0.0015 at p90.
- Any such scheme must drop line numbers from the request state and replace
  the measured 100/20 windowing, which means re-running both gates. That is
  not worth fractions of a cent per edit.

### HTTP read timeout: adopted

The HTTP client set no timeouts, so a stalled connection could hang a query
forever. Local mock servers reproduced each stall mode against jevr's exact
reqwest build (0.12.28):

| Stall mode | No timeout (0.2.0) | `connect_timeout` | `read_timeout` | Total `timeout` |
|---|---|---|---|---|
| Unroutable address | hangs | ends | ends | ends |
| Server accepts and never answers | hangs | hangs | ends | ends |
| Server reads the request and never answers | hangs | hangs | ends | ends |
| Headers sent, then the body stalls | hangs | hangs | ends | ends |
| Upload never read (100 KB and 8 MB) | hangs | hangs | ends | ends |
| Slow but steadily progressing response | completes | completes | completes | cut |

- **`read_timeout` alone ends every stall** without cutting a response that
  is still progressing. It is set to 10 s, the official SDKs' per-operation
  default.
- **10 s is far above real latency.** The slowest response measured was
  0.74 s. A burst of 32 concurrent 24 KB requests had a median of 0.42 s and
  a maximum of 0.54 s, and a 60-option rerank took 0.43 s.
- **Timeouts are retried.** A timeout surfaces as a transport error, so a
  request that stalls on every attempt now fails after about 42 s (4 attempts
  plus backoff) with a warning, and the rest of the query continues. A stall
  after the response headers fails that request without a retry, as any body
  error already did.
- **End to end,** through a proxy that never answers, jevr 0.2.0 was still
  hanging after 75 s. The new build exited after 42.05 s with a warning.
- **Requests are unchanged.** Warm replays of 3 code queries and all 623 BEIR
  queries were byte-identical to 0.2.0, with 0 network requests (nDCG@10
  0.778 / 0.363).

### Cache disk usage: touch on hit adopted, packed store not adopted

The author's cache held 496,888 entries: 110 MB of content taking 2.04 GB on
disk, because every file occupies at least one 4 KiB block on APFS (ext4
behaves the same; btrfs stores files this small inline). Nothing was ever
evicted.

A packed SQLite store was prototyped in Python and in Rust. It used bundled
SQLite in WAL mode, a 32-byte key as the primary key, and a fallback that
reads the old per-file entries.

| Measure | Files (0.2.0) | SQLite store |
|---|---|---|
| Disk for 496,888 entries | 2.04 GB | 148 MB (13.75× smaller) |
| Lookup, page cache warm (p50) | 15.5 µs | 4.5 µs |
| Write (p50) | 275 µs | 31.5 µs |
| Release binary | 6.67 MB | 8.53 MB (+1.87 MB) |
| Peak RSS, warm query | 12.4–12.6 MB | 14.1–14.4 MB (+1.65–1.77 MB) |
| Warm query (median of 20) | 32.7–35.0 ms | 34.8–36.1 ms |
| 14 concurrent writer processes | – | 0 busy errors, 0 lost writes |

- **The packed store is not adopted.** It costs 1.7 MB of peak memory on a
  12.5 MB process and 1.9 MB of binary.
  - Linking the system SQLite instead adds only 0.07 MB of binary and 0.7 MB
    of memory, but a `cargo install` on Linux would then need the SQLite
    library installed.
  - The store also frees no disk until the old files are deleted, and one
    corrupt database file would affect every entry.
- **Pruning by age is the remedy, but only if "age" means last use.** With
  modification time meaning write time, `-mtime +14` would have deleted
  446,767 entries (1.83 GB), including every entry from the 2026-09-23
  benchmark day, whether or not those entries were still being replayed.
- **The touch costs nothing measurable at once-a-day granularity.** Cost per
  cache hit, over 12,000–15,000 cached files with the page cache warm:

  | Variant | Per hit |
  |---|---|
  | Read only (0.2.0) | 11.9–13.6 µs |
  | Read, then reopen for writing and touch | 47 µs |
  | Touch through the open read handle | 34–39 µs |
  | Touch only when last touched over a day ago (adopted) | 12.9–13.6 µs |

  With the adopted variant, warm queries gave identical output in 60 of 60
  runs, and their median time moved by −0.05 to +0.33 ms on ~30 ms. Every
  stale entry was refreshed, a same-day repeat hit wrote nothing, and the
  BEIR replays stayed byte-identical. The prune command is documented in
  docs/GUIDE.md and never runs automatically.

## 11. Replay bundles

The §2 SWE-bench, §3 BEIR and §8 NanoRTEB numbers were re-derived from
cached responses alone, and each benchmark's responses were packed into a
bundle that anyone can replay offline (`benchmarks/README.md`, "Verify the
published numbers offline"). The bundles are attached to the v0.2.2 release;
the v0.3.0 release carries the same three for its own pipeline (end of this
section).

- **Extraction.** A clone of the author's cache, with every modification time
  set to 2000-01-01, was replayed with `--offline`; the touch-on-hit of §10
  refreshed exactly the entries the benchmark used, and the rest were deleted.
  The BEIR responses predate the tool's rename and came from
  `~/.cache/jev-navigator` (43,829 entries), the NanoRTEB responses from
  `~/.cache/jevr` (497,131). The 2026-09-20 SWE-bench runs predate the
  cache, so the benchmark was re-measured live on 2026-10-12 (§2); 1,716 of
  its requests were already in `~/.cache/jev-navigator`.

  | Bundle | Entries | Verifications | Reranks | Billed input tokens |
  |---|---|---|---|---|
  | BEIR | 16,726 | 16,128 | 598 | 22.8 M (36.5 k per query) |
  | SWE-bench Lite | 34,553 | 34,453 | 100 | 200.2 M (4.0 M per instance) |
  | NanoRTEB, three modes | 357,205 | 351,156 | 6,049 | 583.6 M |

- **Replay.** BEIR and SWE-bench replay with 0 requests missing and rankings
  byte-identical to the live runs (BEIR also from a copy unpacked outside any
  git repository, with freshly downloaded and converted data). NanoRTEB
  replays every per-task score in `benchmarks/RTEB.md` but one, Retrieval
  NanoAILACasedocs (28.8, not 27.1; explained there), with 84 / 633 / 452
  requests missing in the retrieval / cap100 / reranking modes. Re-sent live,
  437 of the 452, 71 of the 84 and 564 of the 633 were reranks rejected as
  too large (`HTTP 400 max_tokens_exceeded`; 100 candidates' 25-line heads
  of legal or financial documents reach 350 KB–1 MB); the rest had failed
  transiently in the live run. A rejected or failed request is never cached,
  and jevr falls back the same way offline as it did live, so the replay
  reproduces the live rankings.
- **Live spot-check.** `--spotcheck`; every response reported `jev-1.13.0`.
  Each request was byte-identical to its cached twin, so the differences are
  Jev's draw-to-draw noise:

  | Requests | Sample | Billed | Paired | Mean \|Δp\| | Max \|Δp\| |
  |---|---|---|---|---|---|
  | SciFact verification | 10 queries, seed `spotcheck-2026-10-11` | 542 for both datasets | 300 | 0.0044 | 0.080 |
  | SciFact rerank | | | 10 | 0.0022 | 0.080 |
  | NFCorpus verification | 10 queries | | 202 | 0.0162 | 0.200 |
  | NFCorpus rerank | | | 10 | 0.0040 | 0.120 |
  | SWE-bench verification | 2 instances, seed `spotcheck-2026-10-12` | 306 | 298 | 0.0051 | 0.390 |
  | SWE-bench rerank | | | 4 | 0.0200 | 0.070 |
  | NanoRTEB reranking-mode verification | 10 queries, seed `spotcheck-2026-10-12` | 1,022 | 1,000 | 0.0132 | 0.230 |
  | NanoRTEB reranking-mode rerank | | | 9 | 0.0004 | 0.050 |

  For scale: the two identical file questions of one request differ by
  0.0051 on average across the BEIR bundle, and two unrelated verification
  responses by 0.255 (median 0.110). Responses that did not come from these
  requests would move 16–58× more than the BEIR ones did.
- **Limits.** The replay proves that code, requests and scoring line up; the
  spot-check samples whether the responses are Jev's, and only while
  `jev-1.13.0` is served. The v0.2.2 bundles replay the 0.2.2 pipeline: later
  Stage 1 changes send requests they do not hold (§14), except in NanoRTEB's
  Reranking mode, which still replays byte for byte.
- **The v0.3.0 bundles** replay the pipeline of §14 and §15, extracted the
  same way on 2026-12-01 from the 0.2.2 bundles' answers and the answers
  billed for §14 and §15. A request both pipelines send keeps its 0.2.2
  answer.

  | Bundle | Entries | Verifications | Reranks | Billed input tokens | Replays |
  |---|---|---|---|---|---|
  | BEIR | 18,842 | 18,234 | 608 | 25.8 M (41.4 k per query) | SciFact 0.802, NFCorpus 0.395 |
  | SWE-bench Lite | 7,419 | 7,369 | 50 | 47.3 M (0.95 M per instance) | 0.780 / 0.900 / 0.900 / 0.835 |
  | NanoRTEB, three modes | 350,188 | 344,108 | 6,080 | 574.6 M | means 61.9 / 69.0 / 79.0 |

  BEIR and SWE-bench replay with 0 requests missing, and NanoRTEB with 70 /
  583 / 437 in the retrieval / cap100 / reranking modes: every one a rerank
  over long documents, sent again on 2026-12-01 and failed again (`HTTP 400
  max_tokens_exceeded` on the one inspected, the rejection the 0.2.2 run
  recorded). The Reranking mode's 15 requests
  that had failed transiently on 2026-09-23 are answered now, and its
  rankings are still byte-identical to the 0.2.2 run's. SWE-bench's 50
  reranks are its document lane's; the code lane sends none. No spot-check
  was run on these bundles.

## 12. SWE-bench draw noise and code-lane ordering

Measured 2026-10-12 for about 74 M billed input tokens (~$3.2), to explain
why the §2 re-measurement scored below the 2026-09-20 runs and to test the
code-lane changes that explanation suggested. No pipeline change was
adopted.

### Why the re-measurement scored lower

- **The requests did not change.** The code lane's questions, state keys and
  rerank body are byte-identical between the 2026-09-20 pipeline and 0.2.2
  (the parity of §6), and the 2026-10-12 run replays with 0 requests
  missing, so no request failed either.
- **Single draws spread widely.** Eight fresh verification draws, each
  reranked:

  | Metric | Range over 8 draws | Mean |
  |---|---|---|
  | Recall@1 | 0.70–0.76 | 0.728 |
  | any-gold@10 | 0.88–0.90 | 0.898 |
  | MRR | 0.787–0.830 | 0.808 |

  Both 2026-09-20 runs (0.760 / 0.827) and the 2026-10-12 run
  (0.720 / 0.810) lie inside these ranges.
- **Two of its rank-2 results were near coin flips.** With the 2026-10-12
  verification answers held fixed, eight rerank draws gave Recall@1
  0.72–0.74. In sphinx-7686 the published rerank split 0.55 / 0.45 and put
  the gold file second, which eight redraws did only once. In django-12856
  the gold file scored 0.895, just under the 0.90 gate, so the lane fell
  back to its three best guesses and the rerank put another file first.

**Method.** Each draw re-verifies only the files that can change a
decision: per instance, the code files that scored ≥ 0.80 in the published
run plus its five best, which cover the three-file fallback (252 files,
about 760 verification requests per draw instead of ~34k). They run
through `--candidates` against a fresh cache per draw. Replayed against the
bundle, this restricted pipeline reproduces all 50 published gold ranks
with 0 requests missing. A file below 0.80 would have to move more than
0.10 to cross the gate, twice Jev's ±0.05 noise, and any-gold@10 can only
be under-counted. The eight draws billed 6,856 requests (40.4 M tokens).

### Code-lane ordering: tested, not adopted

Two changes were tested: ordering code by verification score, and giving
the rerank more of each file than its 25-line head. They ran on the eight
draws above and on the 12 concept queries of §4 (cross-market-arb at
`163db00`), in six draws: one full code-lane draw, then five restricted as
above (4,667 requests, 30.6 M tokens). Orderings were compared offline on
the cached draws, so only new rerank contexts billed anything.

| Code-lane ordering | SWE-bench Recall@1 | SWE-bench MRR | Concept P@1 | Concept nDCG@10 |
|---|---|---|---|---|
| Rerank over 25-line heads (shipped) | 0.728 | 0.808 | **0.917** | **0.731** |
| Verification score | **0.760** | **0.826** | 0.889 | 0.697 |
| score + 0.1 × rank probability | 0.733 | 0.810 | 0.903 | 0.703 |
| score + 1.0 × rank probability | 0.733 | 0.811 | 0.917 | 0.723 |
| Rerank over head + best window | 0.740 | 0.810 | 0.819 | 0.703 |

- **Score order wins on bug reports and loses on concept queries.** It beat
  the shipped order on all 8 SWE-bench draws (+1 to +3 instances each) and
  lost nDCG@10 on all 6 concept draws (−0.025 to −0.047). The fusion that
  orders documents (§4) lands between the two on both. Concept queries are
  the shape the tool targets, so the code lane kept pure rerank order
  (until §14's order won on both shapes).
- **Richer rerank context did not help.** Adding each file's best-scoring
  verification window to its head made the code rerank almost
  deterministic, but not more accurate: within noise on SWE-bench (paired
  Recall@1 difference +3, −1, +1, +2 and four zeros) and worse on every
  concept draw. The window alone, with verification held fixed, scored
  0.72 in 15 of 16 rerank draws, against 0.72–0.74 for heads.
- **Ties do not matter.** Score order breaks ties by rank probability;
  breaking them by path instead changed Recall@1 by nothing (4 of 153
  printed multi-file lists tie at the top).

### `git grep` floods: a cost-recall trade-off, unchanged

The union splits the stopword-stripped query on commas and greps each
piece. Bug reports contain code, so pieces such as `]`, `0` or `(x` match
nearly every file, and every hit is verified. Replayed offline against the
bundle (reranks whose kept set changed fall back to score order):

| Grep pieces admitted | Requests | Gold among candidates | Recall@1 | any-gold@10 | MRR |
|---|---|---|---|---|---|
| All (shipped) | 34,463 | 48 / 50 | 0.720 | 0.900 | 0.810 |
| Matching ≤ 300 files | 13,253 | 45 | 0.680 | 0.840 | 0.760 |
| Matching ≤ 30 files (`candidate_cap`) | 8,595 | 44 | 0.680 | 0.820 | 0.750 |
| None (`--no-grep-union`) | 7,872 | 44 | 0.680 | 0.820 | 0.750 |

The floods are brute force: they verify most of the repository and find 4
gold files that BM25's top 30 misses (django-12125, sympy-12419, -15346 and
-21055), for about 4× the requests. The 12 concept queries contain no
commas, and the union added no candidates to any of them. The default
stayed, with `--no-grep-union` to cap the cost of searching with a pasted
bug report, until §14 removed the union: a better Stage 1 ranking reaches
three of those four gold files without it.

### Consequence for the gate

A single SWE-bench draw cannot resolve Recall@1 differences up to 0.06, and
any-gold@10 moves by up to 0.02. Compare arms over several draws, and share
the verification draws when an arm changes only the rerank or the
ordering: it then bills only its own reranks, and a paired difference that
keeps its sign across draws is evidence where one draw is not. By this
measure the §5 packing A/B's Recall@1 change (0.760 → 0.720) is within
draw noise, but its any-gold@10 (0.860) falls below the eight-draw range;
packing also saves no money under per-token billing, so that rejection
stands.

## 13. Question-wording re-tune

Measured 2026-10-12 for about 71 M billed input tokens (~$3.1), to look for
question wordings that score higher on the document and code gates. Every
question the pipeline asks was screened against alternatives: the document
and code verification questions and both rerank Choices. None beat
production by more than draw noise, and no wording changed.

### Method

- **One request, several wordings.** A screening request carries the
  production question set, an identical copy of it, and each alternative,
  over the exact production state of one verification batch or one rerank.
  Every wording judges the same input in the same draw, and the copy
  measures the noise floor. The extra sets leave production's answers
  intact: on 15 SWE-bench batches, production answers inside two- and
  three-set requests differed from the bundle's by mean |Δp| 0.021–0.022,
  against 0.024 for a fresh production-only request. Each extra set adds
  about 780 input tokens to a code request (+13 %).
- **Byte identity.** The screen builds jevr's requests outside the binary.
  Its production-only bodies hash to the published bundles' cache keys: all
  16,128 BEIR verification bodies, all 598 BEIR rerank bodies, all 50
  SWE-bench rerank bodies, and the 11 SWE-bench files checked.
- **Coverage.**
  - Documents: every (query, candidate) pair of the published BEIR SciFact
    and NFCorpus runs (16,128 pairs), ordered as the pipeline orders them
    (score + rank probability, with the published rerank held fixed).
  - Code: the 12 concept queries of §4 with all 30 candidates each, and for
    the 50 SWE-bench instances the gold files, the 10 best-scoring other
    files and 5 random others (3,511 requests).
  - Reranks: the published kept sets of the 598 non-empty BEIR queries, and
    the 43 multi-file code kept sets (SWE-bench's replayed from its bundle,
    the concept queries' from two verification draws).
- **SWE-bench was not re-run end to end.** A pass bills ~34k requests,
  mostly `git grep` floods (§12); the screened files include every gold
  file and its strongest competitors, which decide Recall@1.

### Document verification

Fused nDCG@10 relative to the in-request production set; brackets are 95 %
paired bootstrap intervals.

| Wording | SciFact | NFCorpus |
|---|---|---|
| Production (absolute) | 0.7789 | 0.3624 |
| Published run, another production draw | −0.0007 | +0.0010 |
| Identical copy of production | −0.0002 | +0.0007 |
| "directly address `concept`, its specific subject, question or claim, rather than only a related topic", with matching criteria | +0.0012 [−0.0010, +0.0037] | −0.0008 [−0.0039, +0.0024] |
| "substantively cover or explain `concept`", no criteria | −0.0010 [−0.0059, +0.0039] | −0.0035 [−0.0072, +0.0001] |
| "contain information that answers, explains, or gives evidence about `concept`", with criteria | +0.0015 [−0.0009, +0.0039] | −0.0009 [−0.0044, +0.0028] |
| Mean of production and "directly address" | +0.0013 [−0.0004, +0.0033] | +0.0012 [−0.0010, +0.0034] |
| Production with its second file-question copy in "directly address" wording | +0.0006 [−0.0008, +0.0020] | +0.0017 [+0.0002, +0.0033] |

- **The wording is at a plateau.** Every effect is within about twice the
  difference between two production draws (the published run against the
  in-request set). Only the two arms that keep production in the mix gain
  on both datasets, by 0.0006–0.0017, and one of the ten intervals excludes
  zero, by 0.0002. Adopting any of them would change the document cache
  keys, invalidate the document entries of all three replay bundles and
  need a new `doc_threshold`, for a gain no larger than draw noise.
- **The ceiling is elsewhere.** Production separates relevant from
  non-relevant candidates with pooled AUC 0.967 (SciFact) and 0.840
  (NFCorpus). Ordering the same candidates perfectly would reach 0.862 /
  0.462, and Stage 1 retrieves 0.859 / 0.194 of each query's relevant
  documents. On NFCorpus the candidate set, not the question, bounds the
  score.

### Code verification

Concept: the 12 queries' 30 candidates each. SWE-bench: the 48 instances
with a gold file among the screened files.

| Wording | Concept macro-F1 at 0.90 | Concept AUC | Concept queries with a correct top file | SWE-bench gold scored first | SWE-bench instances keeping gold at 0.90 | SWE-bench AUC |
|---|---|---|---|---|---|---|
| Production | 0.588 | 0.920 | 10 / 12 | 39 / 48 | 41 | 0.976 |
| Identical copy of production | 0.584 | 0.919 | 10 / 12 | 38 / 48 | 41 | 0.977 |
| Production without criteria | 0.565 | 0.909 | 8 / 12 | 34 / 48 | 39 | 0.975 |
| "implement `concept` itself, or exist specifically to support it, rather than belong to a neighboring feature of the same subsystem" | 0.489 | 0.919 | 11 / 12 | 36 / 48 | 18 | 0.964 |
| "where the behavior that `concept` describes is implemented" | 0.584 | 0.907 | 8 / 12 | 34 / 48 | 31 | 0.976 |
| Mean of production and "neighboring feature" | 0.593 | 0.921 | 11 / 12 | 37 / 48 | 24 | 0.972 |

- **Production wins.** Dropping the criteria or describing behavior loses
  on both benchmarks.
- **The stricter "neighboring feature" wording trades recall for a better
  top file.** It puts a correct file first on 11 of 12 concept queries, but
  keeps 40 concept files at 0.90 against production's 74, and 30 of 50
  SWE-bench instances keep no screened file at all (production: 5). It
  would need a new code threshold and still ranks SWE-bench gold first less
  often. Its mean with production and the other combinations tried rank
  gold first on 35–37 of 48.

### Rerank wording

BEIR, fused nDCG@10 relative to production, ordering by the mean of two
in-request draws:

| Choice wording ("Which file in `files` …") | SciFact | NFCorpus |
|---|---|---|
| Production: "most likely contains what `concept` describes" (absolute) | 0.7782 | 0.3632 |
| "best answers or addresses `concept`" | +0.0004 [−0.0042, +0.0050] | +0.0001 [−0.0014, +0.0020] |
| "is most relevant to `concept`" | −0.0009 [−0.0066, +0.0051] | +0.0002 [−0.0012, +0.0017] |
| "most directly answers, explains, or gives evidence about `concept`" | −0.0008 [−0.0074, +0.0059] | +0.0004 [−0.0011, +0.0019] |
| No rerank: verification score order | −0.0144 [−0.0254, −0.0045] | −0.0010 [−0.0044, +0.0023] |

Every alternative wording's interval includes zero.

Code, ordering by the mean of three in-request draws. Concept scores cover
24 kept sets (12 queries × 2 verification draws); the bundle's own rerank
answers reproduce the published SWE-bench 0.720 Recall@1 / 0.810 MRR.

| Choice wording ("Which file in `files` …") | SWE-bench Recall@1 | SWE-bench MRR | Concept P@1 | Concept nDCG@10 |
|---|---|---|---|---|
| Production: "most likely implements what `concept` describes" | 0.740 | 0.817 | 0.917 | 0.715 |
| "would a developer most likely need to change to work on what `concept` describes" | 0.700 | 0.797 | 0.917 | 0.724 |
| "is the main implementation of what `concept` describes" | 0.700 | 0.800 | 0.917 | 0.714 |
| "contains the code that most directly implements what `concept` describes" | 0.680 | 0.787 | 0.917 | 0.719 |

- **Every alternative lost SWE-bench instances and gained none**: 2, 2 and
  3 instances lose their gold file at rank 1. The "need to change" wording
  raised concept nDCG@10 by 0.009, with 5 kept sets better and 2 worse.
- **In-request Choice draws are nearly deterministic** (mean |Δp| 0.006
  between copies), so averaging them adds little; separate requests vary
  more (Recall@1 0.72–0.74 over eight rerank draws, §12).

### `doc_threshold` sweep

Macro-F1 of the printed documents against the qrels (relevant = gain > 0),
on the published BEIR runs with `top_k` 10. The threshold-0 run's rank
probabilities order the cap; "with fallback" counts the three
below-threshold guesses an empty lane prints.

| `doc_threshold` | 0.30 | 0.35 | 0.40 | 0.50 | 0.55 | 0.60 | 0.65 | 0.70 | 0.90 |
|---|---|---|---|---|---|---|---|---|---|
| SciFact, kept set | 0.542 | 0.549 | 0.547 | 0.529 | 0.520 | 0.492 | 0.476 | 0.449 | 0.313 |
| SciFact, with fallback | 0.599 | 0.610 | 0.615 | 0.613 | 0.611 | 0.597 | 0.597 | 0.586 | 0.538 |
| NFCorpus, kept set | 0.176 | 0.177 | 0.177 | 0.167 | 0.165 | 0.162 | 0.159 | 0.153 | 0.111 |
| NFCorpus, with fallback | 0.176 | 0.178 | 0.179 | 0.175 | 0.174 | 0.173 | 0.172 | 0.169 | 0.158 |

The kept-set curve, which §4's figures use, peaks at 0.35–0.40; this
corrects an earlier 0.55–0.65 plateau claim. Counting the fallback, 0.60 is
within 0.018 (SciFact) and 0.006 (NFCorpus) of the peak, and 0.50, at the
Noul coin-flip floor, would gain 0.016 and 0.002. No nDCG@10 gate depends
on the threshold (the BEIR and RTEB runs use threshold 0); 0.60 is
unchanged.

## 14. Stage 1 ranking and request-free code ordering

Measured 2026-12-01 for 135.3 M billed input tokens ($5.68, 28,992
responses), to find changes that improve score, cost and latency together
instead of trading one for another. Three were adopted:

- **Stage 1 weighs the query and drops the `git grep` union.** In both
  lanes a term the query repeats counts more, with saturation (`bm25_k3`),
  and the terms of the query's first line count more still (`title_boost`).
  The code lane adds the BM25 of each file's best 100-line window
  (`window_weight`), on Stage 2's window grid cut at the file's last token.
- **The document lane matches stems and expands the query once** from its
  own ten best documents (`doc_feedback_weight`).
- **The code lane orders its kept files without a request**: best-window
  answer + whole-file answer − `code_rank_prior` × ln(1 + Stage 1 rank).
  Documents keep the listwise rerank and its fusion.

Verification is untouched: the same questions, windows, caps and gates, so
a file both pipelines verify gets the same request.

| Measure | 0.2.2 | This pipeline |
|---|---|---|
| SWE-bench Lite Recall@1, mean of draws | 0.728 (8 draws) | **0.768** (5 draws) |
| SWE-bench Lite any-gold@10, mean of draws | **0.898** | 0.864 |
| SWE-bench Lite MRR, mean of draws | 0.808 | 0.815 |
| SWE-bench Lite, requests and bill per instance | 691, $0.168 | **148, $0.040** |
| Held-out localization (265 tasks), Recall@1 / any-gold@10 | 0.679 / 0.849 | **0.743** / 0.860 |
| Concept queries (12), P@1 / nDCG@10, same answers | 0.917 / 0.785 | **1.000 / 0.818** |
| BEIR SciFact nDCG@10 | 0.778 | **0.802** |
| BEIR NFCorpus nDCG@10 | 0.363 | **0.395** |
| NanoRTEB Retrieval at defaults, mean nDCG@10 | 60.5 | **61.9** |
| NanoRTEB Reranking, mean nDCG@10 | 79.0 | 79.0 (results byte-identical) |

**What it costs: any-gold@10 on the code gate falls by 0.034**, about 1.7
of the 50 instances. One instance is structural: django-12125's gold file
ranks 244th in Stage 1 (322nd in 0.2.2's BM25), and only the grep floods
reached it. The rest are
gold files that score 0.89–0.90, on the gate's edge, in instances where
another candidate clears it (see "End to end"). §15 puts a floor under the
gate that prints them, and any-gold@10 is 0.900 again.

### Method

- **Sets.**
  - SWE-bench Lite: the gate's 50 instances (§2) end to end, and the other
    250 Lite instances for Stage 1 alone, which needs no request.
  - Three held-out localization sets, scored as `swebench.py` scores:
    - *Public issues* (51): SWE-bench-Live/MultiLang at revision `b0c7fbf`,
      instances created from 2026-07-01 on, in 31 repositories (Rust, Java,
      C++, C, C#, JavaScript). The query is the problem statement and gold
      is the 1 to 3 files the patch edits.
    - *Commit subjects* (107): commits of three private repositories. The
      code is the commit's parent, the query is the commit's subject (63
      characters at the median) and gold is the 1 to 3 source files it
      edits.
    - *Issue statements* (107): the same commits, with an issue report of
      57–147 words written from each commit's message and diff.
  - The 12 concept queries of §4 and §12. Their original labels are lost; agents re-labelled the queries on
    2026-11-30 by reading the repository without jevr: 60 confident files
    ("strict") and 47 borderline ones ("lenient" counts both). Scores here
    are not comparable with §12's.
  - BEIR SciFact and NFCorpus (§3) and NanoRTEB Retrieval at defaults (§8),
    end to end.
- **Draws.** Every set has one full draw. SWE-bench and the concept
  queries have four more, restricted as in §12 to the files that can change
  a decision: the code files at ≥ 0.80 in the full draw, or the five best
  (254 and 124 files, 757 and 665 requests per draw). A request the 0.2.2
  runs had already sent was answered from their caches, so the full draws
  share those answers with the 0.2.2 numbers they are compared with.
- **Offline arms.** A build that records every verification answer let
  gates, fallbacks and orderings be compared on the same answers without a
  request. For the ordering comparison it also asked 0.2.2's code rerank
  beside the new order.
- **This section's build reproduces the numbers** (the release adds §15's
  floor, which changes the code results it prints). Without the recording, it
  replays the full draws of all 3,340 queries with the results reported
  here and 0 requests missing, but for 70 NanoRTEB reranks: one per query
  on NanoAILACasedocs (50) and NanoFinQA (20), the long-document tasks whose
  reranks the API rejects as too large (§11). Through
  `rteb.py --offline reranking` it reproduces the published Reranking
  results byte for byte, with the published 452 requests missing: under
  `--candidates`, document requests and ordering are unchanged.

### Stage 1 on code

Share of tasks whose first gold file is within the code lane's first N, over
all 565 localization tasks. Each row adds to the one above:

| Ranking | Top 1 | Top 5 | Top 10 | Top 30 |
|---|---|---|---|---|
| 0.2.2 BM25, without the grep union | 0.460 | 0.731 | 0.812 | 0.894 |
| + `title_boost` 3 | 0.471 | 0.786 | 0.862 | **0.933** |
| + `bm25_k3` 2 | 0.478 | 0.793 | 0.860 | 0.927 |
| + `window_weight` 0.5 (adopted) | **0.499** | **0.804** | **0.865** | 0.929 |
| + stems | 0.485 | 0.800 | 0.860 | 0.926 |
| + stems and feedback at weight 0.1 | 0.437 | 0.770 | 0.844 | 0.920 |

By set, 0.2.2 → adopted:

| Set | Tasks | Top 5 | Top 30 |
|---|---|---|---|
| SWE-bench Lite, the gate's sample | 50 | 0.620 → 0.820 | 0.880 → 0.940 |
| SWE-bench Lite, the other instances | 250 | 0.632 → 0.736 | 0.844 → 0.888 |
| Public issues | 51 | 0.608 → 0.608 | 0.725 → 0.843 |
| Commit subjects | 107 | 0.879 → 0.879 | 0.991 → 0.991 |
| Issue statements | 107 | 0.925 → 0.963 | 1.000 → 1.000 |
| Pooled | 565 | 0.731 → 0.802 (+50 / −10 tasks) | 0.894 → 0.929 (+24 / −4) |

- **The title carries most of it.** A pasted bug report names its subject
  in its first line and then quotes code at length, and the quoted code
  outvotes the title. In a one-line query every term is in the title and
  gets the same boost.
- **`bm25_k3` and the window move gold up inside the top 30** (top 1
  0.471 → 0.499) and leave the top 30 two tasks below the title alone.
  The ordering below uses that rank, and `bm25_k3` also raises recall on
  long document queries (next section). Title boosts of 2 and 4 and a
  window weight of 1.0 score like the adopted values (top 1 0.496–0.506,
  top 30 0.927–0.929).
- **Stems and feedback lose gold files on code**, where identifiers are
  exact, so the code lane has neither.
- **The grep union is gone.** On bug reports it verified most of a
  repository to find 4 gold files BM25's top 30 missed (§12). The new
  ranking puts 3 of those 4 in its top 30 by itself: 47 of SWE-bench's 50
  gold files are among the verified candidates, against 48 with the union
  and 44 without, from 30 code candidates per instance instead of 331. On
  the public issues, 43 of 51 against 41, from 30 instead of 424. The
  concept queries never got a candidate from the union (§12).

### Stage 1 on documents

R@30 is the share of a query's relevant documents among the 30 candidates;
the ceiling is the nDCG@10 a perfect ordering of those candidates would
reach (NanoRTEB: mean of the 14 tasks). Each row adds to the one above:

| Ranking | SciFact R@30 / ceiling | NFCorpus R@30 / ceiling | NanoRTEB ceiling |
|---|---|---|---|
| 0.2.2 BM25 | 0.859 / 0.862 | 0.194 / 0.462 | 0.679 |
| + `title_boost` 3 and `bm25_k3` 2 | 0.859 / 0.862 | 0.194 / 0.461 | 0.688 |
| + stems | 0.896 / 0.899 | 0.199 / 0.474 | 0.697 |
| + feedback at weight 0.1 (adopted) | 0.892 / 0.894 | **0.243 / 0.523** | **0.699** |
| + feedback at weight 0.2 instead | 0.890 / 0.892 | 0.246 / 0.529 | 0.691 |

End to end (`--threshold 0 --top-k 10`, the §3 protocol):

| Pipeline | SciFact nDCG@10 | NFCorpus nDCG@10 |
|---|---|---|
| 0.2.2 | 0.7782 | 0.3634 |
| Query weights and stems | 0.7997 | 0.3765 |
| + feedback (adopted) | **0.8024** | **0.3952** |
| Adopted − 0.2.2, 95 % paired bootstrap | +0.0242 [+0.007, +0.044] | +0.0318 [+0.020, +0.045] |

- **Stems help where prose inflects** (SciFact), and **feedback helps where
  queries are short and relevant documents many** (NFCorpus, whose
  candidate set bounded the score, §13). NFCorpus is now within 0.004 of
  the best verified zero-shot reranker (0.399, §3). 22 SciFact queries
  improved and 12 got worse; on NFCorpus, 89 and 45. Stage 1's own order
  scores nDCG@10 0.692 and 0.344 (0.671 and 0.310 for 0.2.2, §3).
- **On NanoRTEB's long queries the two query weights do different work.**
  The title boost alone leaves the ceiling at 0.680 and lifts the nDCG@10
  of Stage 1's own order from 0.394 to 0.419; `bm25_k3` is what raises the
  ceiling to 0.688.
- **The feedback is deliberately light.** The 10 terms that best tell the
  query's 10 best documents from the corpus take 0.1 of the query's weight.
  At 0.2 the NanoRTEB ceiling is already below no feedback (0.691 against
  0.697), and at 0.5 and 0.7, tried without the query weights, it fell to
  0.660 and 0.647 against 0.685 for stems alone: long specialized queries
  drift.
- **The window term adds nothing on documents** (SciFact ceiling
  0.899 → 0.895, NanoRTEB 0.697 → 0.696), so the document lane has none.

NanoRTEB Retrieval at defaults, all 2,390 queries, nDCG@10 × 100. The 0.2.2
column is the bundle's replay (§11):

| Task | 0.2.2 | This pipeline |
|---|---|---|
| NanoAILACasedocs | 28.8 | 29.7 |
| NanoAILAStatutes | 38.0 | 36.1 |
| NanoApps | 9.0 | 10.0 |
| NanoCUREv1 | 66.0 | 69.3 |
| NanoChatDoctor | 47.8 | 49.5 |
| NanoDS1000 | 88.9 | 89.0 |
| NanoFinQA | 88.3 | 88.4 |
| NanoFinanceBench | 80.0 | 79.7 |
| NanoFreshStack | 41.3 | 41.0 |
| NanoHC3Finance | 47.8 | 52.5 |
| NanoHumanEval | 78.5 | 79.1 |
| NanoLegalSummarization | 67.0 | 68.5 |
| NanoMBPP | 70.5 | 74.2 |
| NanoWikiSQL | 95.5 | 99.3 |
| **Mean** | **60.5** | **61.9** |

Eleven tasks rise and three fall. The mean of tasks rises by 1.36 (95 %
bootstrap interval 0.49 to 2.25) and the mean over queries by 1.62 ± 0.89;
291 queries improve and 227 get worse. The leaderboard rank of §8 was not
recomputed; §15 repeats the `candidate_cap: 100` run.

### Code-lane ordering

Every order below sorts the same kept files, from the same verification
answers, at the 0.90 gate. Localization: Recall@1 on the full draws, with
the tasks whose first result becomes right or wrong against the rerank.
Concept: means of five draws.

| Order of the kept code files | SWE-bench | Public issues | Commit subjects | Issue statements | Pooled (MRR) | Tasks gained / lost | Concept P@1 / nDCG@10, strict | Concept nDCG@10, lenient |
|---|---|---|---|---|---|---|---|---|
| Listwise rerank (0.2.2) | 0.720 | 0.667 | 0.523 | 0.879 | 0.698 (0.762) | | 0.917 / 0.785 | 0.716 |
| Verification score | 0.720 | 0.608 | 0.505 | **0.916** | 0.695 (0.765) | +20 / −21 | 0.833 / 0.754 | 0.721 |
| Stage 1 rank | **0.780** | 0.588 | 0.542 | 0.841 | 0.689 (0.765) | +29 / −32 | 1.000 / 0.802 | 0.744 |
| Window answer + file answer | 0.700 | 0.667 | 0.551 | 0.879 | 0.705 (0.770) | +18 / −16 | 0.917 / 0.782 | 0.721 |
| … − 0.03 × ln(1 + rank) | 0.740 | **0.686** | 0.626 | 0.897 | **0.746** (0.797) | +29 / −14 | 1.000 / **0.820** | 0.742 |
| … − 0.05 × ln(1 + rank) (adopted) | 0.760 | 0.647 | **0.636** | 0.897 | **0.746** (0.798) | +31 / −16 | **1.000** / 0.818 | **0.747** |
| … − 0.08 × ln(1 + rank) | 0.760 | 0.608 | 0.598 | 0.897 | 0.727 (0.788) | +31 / −22 | 1.000 / 0.804 | 0.741 |
| Score − 0.03 × ln(1 + rank) | **0.780** | 0.608 | 0.579 | 0.888 | 0.721 (0.783) | +31 / −24 | | |

- **No single signal beats the rerank; together they do.** The gate's
  score is the larger of a file's two answers and ties near 1.0 (the reason
  score order lost on concept queries in §12). Their sum separates those
  ties, and the Stage 1 rank settles the rest in favor of the file the
  query's own words point at.
- **Dropping the request loses nothing, and the gain is probable, not
  proven.** Pooled, 31 tasks gain a right first result and 16 lose one
  (exact sign test p = 0.040), but the prior was chosen on these tasks.
  Choosing it on three sets and reading the fourth picks 0.03 or 0.05 and
  gives 0.740, 0.647, 0.626 and 0.897 (+28 / −15). The commit subjects
  carry the gain (+16 / −4, p = 0.012); SWE-bench (+4 / −2), issue
  statements (+8 / −6) and public issues (+3 / −4) are within noise.
- **It holds across draws.** On each of the five SWE-bench draws the new
  order has 1 to 3 more instances right than the rerank of the same answers
  (Recall@1 0.768 against 0.724). On each of the five concept draws its
  nDCG@10 is higher on both labelings (strict 0.812–0.828 against
  0.775–0.799).
- **The prior has a plateau.** 0.03 and 0.05 score alike, and the pooled
  Recall@1 falls from 0.065 on (0.733, then 0.727 at 0.08).

### End to end

0.2.2 → this pipeline, scored over every printed result as the harness
does. SWE-bench compares the published draw with the new full draw; p is an
exact two-sided sign test.

| Set | Tasks | Recall@1 | any-gold@10 | all-gold@10 | MRR | First result gained / lost |
|---|---|---|---|---|---|---|
| SWE-bench Lite | 50 | 0.720 → 0.760 | 0.900 → 0.860 | 0.900 → 0.860 | 0.810 → 0.810 | +4 / −2 |
| Public issues | 51 | 0.608 → 0.647 | 0.725 → 0.765 | 0.490 → 0.510 | 0.663 → 0.703 | +5 / −3 |
| Commit subjects | 107 | 0.523 → 0.636 | 0.776 → 0.785 | 0.439 → 0.449 | 0.619 → 0.702 | +16 / −4 |
| Issue statements | 107 | 0.869 → 0.897 | 0.981 → 0.981 | 0.570 → 0.570 | 0.918 → 0.936 | +9 / −6 |
| Pooled | 315 | 0.686 → 0.746 | 0.857 → 0.860 | 0.565 → 0.565 | 0.758 → 0.799 | +34 / −15 (p = 0.009) |

SWE-bench over draws:

| Pipeline | Recall@1 | any-gold@10 | MRR |
|---|---|---|---|
| 0.2.2, 8 draws (§12) | 0.70–0.76, mean 0.728 | 0.88–0.90, mean 0.898 | 0.787–0.830, mean 0.808 |
| This pipeline, 5 draws | 0.74–0.80, mean 0.768 | 0.84–0.88, mean 0.864 | 0.790–0.840, mean 0.815 |

- **Where any-gold@10 goes.** The new draws miss 6 to 8 instances, and the
  published 0.2.2 draw missed 5. Both miss django-13158 and
  matplotlib-25433 (gold scores 0.6–0.7), pytest-7490 and sympy-13895 (gold
  is not a candidate) and, in most draws, sympy-18057 (0.87–0.88). The new
  pipeline adds django-12125, which only the floods reached, and in some
  draws django-12856 and django-15902: their gold files score 0.89–0.90
  while another candidate clears the gate, so no fallback prints them.
- **Concept queries keep their kept sets.** One draw of each pipeline:
  strict precision / recall / macro-F1 0.644 / 0.739 / 0.656 (0.2.2) and
  0.652 / 0.744 / 0.662, with 5.75 code files printed per query in both.

### Cost and latency

Requests and bill per cold query, from the recorded token counts:

| Set | Requests | Billed |
|---|---|---|
| SWE-bench Lite | 691 → 148 | $0.168 → $0.040 |
| Public issues | 727 → 209 | $0.142 → $0.057 |
| Commit subjects | 111 → 111 | $0.028 → $0.028 |
| Issue statements | 126 → 118 | $0.033 → $0.031 |
| Concept queries | 158 → 158 | $0.041 → $0.042 |
| BEIR SciFact | 31.0 → 31.0 | $0.0018 → $0.0018 |
| BEIR NFCorpus | 23.0 → 29.5 | $0.0013 → $0.0017 |

- **A pasted bug report costs a quarter to two fifths of what it did**, and
  every other shape costs the same. NFCorpus costs 30 % more: with stems
  and feedback more of its short queries fill all 30 candidate slots.
- **Cost is cents per query on a code repository**, not the "about a cent"
  earlier text cited, which holds for document corpora.
- **Fewer round trips.** Cold latency was not measured end to end; its
  parts were. One wave of up to 32 concurrent verification requests took
  0.29 s at the median (p10 0.22 s, p90 0.42 s, over 222 one-wave queries
  of the restricted draws), and a SWE-bench instance needs 5 waves instead
  of 22. The code lane's rerank round trip (0.43 s for 60 options, §10) is
  gone, which a query saves when it keeps no documents: the code and
  document reranks ran concurrently (§9).
- **The local stage**: walk, ranking, reading the candidates and building
  the requests, timed offline against an empty cache. Medians of 9
  interleaved runs on an Apple M3 Max:

  | Query | 0.2.2 | This pipeline |
  |---|---|---|
  | Django, concept query | 170 ms | 152 ms |
  | Django, 4.7 KB bug report | 5,696 ms | 182 ms |
  | SciFact (5,183 documents) | 55 ms | 64 ms |
  | NFCorpus (3,633 documents) | 42 ms | 48 ms |
  | pallets/flask | 32 ms | 22 ms |

  The bug report's 5.7 s went to the grep union and to reading its
  hundreds of hits. Documents pay 6–9 ms for stemming and the feedback
  pass. Files are still scanned once, on every core; a first build that
  scanned them again for the feedback pass took 107 ms and 85 ms on the
  two BEIR corpora.

### Measured and not adopted

- **A lower code gate.** SWE-bench and concept: means of five draws.
  Held-out: the three held-out sets, one draw, code results only.

  | `threshold` | SWE-bench Recall@1 | SWE-bench any-gold@10 | Concept strict P / R / F1 | Concept lenient F1 | Held-out Recall@1 | Held-out any-gold@10 | Held-out files printed |
  |---|---|---|---|---|---|---|---|
  | 0.90 | 0.768 | 0.864 | 0.666 / 0.759 / 0.671 | 0.659 | 0.743 | 0.857 | 2.7 |
  | 0.88 | 0.780 | 0.888 | 0.651 / 0.820 / 0.693 | 0.691 | 0.736 | 0.864 | 3.1 |
  | 0.87 | 0.780 | 0.900 | 0.648 / 0.829 / 0.695 | 0.693 | 0.736 | 0.864 | 3.3 |
  | 0.85 | 0.780 | 0.900 | 0.618 / 0.845 / 0.680 | 0.690 | 0.740 | 0.879 | 3.7 |

  A gate of 0.87 restores SWE-bench's any-gold@10 in every draw and raises
  the concept F1 in every draw on both labelings. The held-out sets do not
  confirm it: the first result is right on 2 fewer tasks, 2 more tasks have
  a gold file printed, and 16–24 % more files print. SWE-bench is the
  sample most of this section was tuned on, so the gate stays at 0.90; at
  0.80 the concept precision is 0.526. Four more held-out draws traced the
  losses to the queries nothing answers at 0.90, and a floor under the gate
  keeps the gains without them (§15).
- **Padding short kept lists with below-gate guesses.** Printing at least
  three files raised pooled any-gold@10 from 0.857 to 0.889 (3.4 files
  printed instead of 2.5) and cut the concept strict precision from 0.652
  to 0.610; at least two files reached 0.879 at 2.9 files. Either mixes
  guesses with matches, which agents quote as findings (§7).
- **Another `candidate_cap`.** At 10 / 15 / 20 / 30 code candidates, pooled
  Recall@1 is 0.730 / 0.740 / 0.746 / 0.746, any-gold@10 0.825 / 0.841 /
  0.851 / 0.857 and the concept strict recall 0.655 / 0.676 / 0.719 /
  0.744; a cap of 20 would bill 22–32 % less. A deeper cap finds little:
  gold is in Stage 1's top 30 / 50 / 100 on 0.962 / 0.968 / 0.981 of the
  315 tasks.
- **Verifying only part of a long file.** Sending a file's lexically best
  request first, and the others only if it scores at least 0.1 (code) or
  0.05 (documents), lost none of 1,491 kept files, but saves only 3–23 %
  of this pipeline's requests and adds a round trip to small queries. One
  request per file over selected windows kept only 65–85 % of the kept
  files, and the best request alone lost 12–17 % of the kept gold files.
- **A request-free or speculative document order.** Asking the document
  rerank over all candidates beside verification, instead of over the kept
  set after it, measured −0.0097 ± 0.0113 on SciFact and −0.0015 ± 0.0048
  on NFCorpus; request-free orders lost 0.016–0.03 on SciFact. Documents
  keep the sequential rerank.
- **Other Stage 1 variants.** Path and definition-line field weights,
  other `bm25_k1` and `bm25_b`, and dropping low-weight query terms showed
  no effect that held across sets.

### Limits

- **The settings were chosen in view of these sets.** Stage 1 was tuned on
  all 565 localization tasks and on the three document benchmarks'
  ceilings, and the rank prior on the 315 end-to-end tasks. The
  leave-one-set-out reading above is the only held-out estimate.
- **Single draws.** Only SWE-bench and the concept queries have several
  here; the held-out sets (until §15) and the document benchmarks have one,
  and of the localization sets only the commit subjects move by more than a
  single draw's noise on their own.
- **Labels.** The concept labels were made by agents, for 12 queries on
  one repository.
- **Not re-measured.** Loc-Bench (§2) and the leaderboard ranks (§8).
  NanoRTEB at `candidate_cap: 100` was repeated later (§15).
- **Replay.** The v0.2.2 bundles do not hold this pipeline's requests: 863
  (SWE-bench), 3,097 (SciFact), 4,195 (NFCorpus) and about 6,250 (NanoRTEB
  Retrieval) are missing. The v0.3.0 bundles hold them (§11); the held-out
  sets have no bundle.

## 15. A floor under the code gate

Measured 2026-12-01 for 159.0 M billed input tokens ($6.68, 23,916
responses): four more draws of §14's three held-out sets, to settle the
lower code gate that §14 measured on one held-out draw and set aside.

Adopted: **`code_floor` 0.87.** A code file that reaches `threshold` (0.90)
is a match, and the code files down to the floor print with it. When no
code file reaches 0.90 nothing changes: up to three best guesses print,
flagged, and the exit code is 1 unless a document matches. Requests,
questions and the order of the printed files are untouched, and so is the
document lane.

Means of five draws, code results only. A plain gate lowers `threshold`
itself; "files" is the number of code files printed per query:

| Code gate | SWE-bench Recall@1 / any-gold@10 / MRR | Files | Held-out Recall@1 / any-gold@10 / MRR | Files | Concept strict P / R / F1 | Concept lenient F1 |
|---|---|---|---|---|---|---|
| 0.90 (§14) | 0.768 / 0.864 / 0.815 | 1.48 | 0.724 / 0.851 / 0.782 | 2.66 | 0.666 / 0.759 / 0.671 | 0.659 |
| Plain gate 0.87 | 0.780 / 0.900 / 0.836 | 1.74 | 0.724 / 0.864 / 0.788 | 3.26 | 0.648 / 0.829 / 0.695 | 0.693 |
| 0.90, floor 0.88 | 0.780 / 0.888 / 0.833 | 1.68 | 0.724 / 0.870 / 0.790 | 3.15 | 0.651 / 0.820 / 0.693 | 0.691 |
| **0.90, floor 0.87 (adopted)** | **0.780 / 0.900 / 0.836** | 1.77 | 0.725 / **0.874** / 0.793 | 3.37 | 0.648 / 0.829 / **0.695** | **0.693** |
| 0.90, floor 0.86 | 0.780 / 0.900 / 0.836 | 1.85 | 0.728 / 0.879 / 0.796 | 3.59 | 0.633 / 0.839 / 0.689 | 0.691 |
| 0.90, floor 0.85 | 0.780 / 0.900 / 0.836 | 1.92 | 0.728 / 0.884 / 0.798 | 3.78 | 0.618 / 0.845 / 0.680 | 0.690 |

By set, the 0.90 gate → a plain 0.87 gate / the adopted floor. The last
two columns count the tasks that gain or lose a gold file in their top ten
against the 0.90 gate, summed over the five draws:

| Set | Tasks | Recall@1 | any-gold@10 | Plain 0.87 | Floor 0.87 |
|---|---|---|---|---|---|
| SWE-bench Lite | 50 | 0.768 → 0.780 / 0.780 | 0.864 → 0.900 / 0.900 | +9 / −0 | +9 / −0 |
| Public issues | 51 | 0.635 → 0.612 / 0.620 | 0.765 → 0.737 / 0.780 | +4 / −11 | +4 / −0 |
| Commit subjects | 107 | 0.594 → 0.606 / 0.606 | 0.770 → 0.793 / 0.796 | +14 / −2 | +14 / −0 |
| Issue statements | 107 | 0.895 → 0.895 / 0.895 | 0.974 → 0.996 / 0.996 | +12 / −0 | +12 / −0 |
| Held-out, pooled | 265 | 0.724 → 0.724 / 0.725 | 0.851 → 0.864 / 0.874 | +30 / −13 | +30 / −0 |

- **Why a plain lower gate fails on the held-out sets.** No code file
  reaches 0.90 on 10 % of the SWE-bench tasks and on 14–23 % of the
  held-out ones, and those print three guesses. On 2 % and 4–9 % of the
  tasks some of the guesses score 0.87 to 0.90. A plain 0.87 gate keeps
  those and drops the other guesses, the gold file among them: 13
  top-ten losses over the five draws, 11 of them on the public issues,
  which have the most queries that nothing answers at 0.90.
- **The floor keeps every file the gate keeps.** With a file at 0.90 it
  keeps every file the 0.90 gate keeps and more, and without one the same
  guesses (a property test in `src/verify.rs`). Only the `top_k` cap can
  then drop a file: over the five draws of the 327 tasks, more than ten
  code files clear the floor 80 times of 1,635, and 23 times a file the
  0.90 gate printed falls off the end, never a gold file. In each draw 4 to 8 of the 265 held-out
  tasks gain a gold file in their top ten and none loses one (exact sign
  test p from 0.125 to 0.008); over all 315 localization tasks, 6 to 11
  (p ≤ 0.031 in every draw). Held-out all-gold@10 rises from 0.519 to
  0.566.
- **Recall@1 does not move beyond noise.** The order (§14) does not know
  the gate, so a file from the band can take first place from a right file
  above it, or give it to one. Over the five draws the first result becomes
  right 10 times and wrong 5 times: SWE-bench +3 / −0, commit subjects
  +6 / −0, issue statements +1 / −1, public issues +0 / −4 (one task, in
  four draws).
- **0.87 is where SWE-bench recovers.** Its any-gold@10 is 0.900 in all
  five draws, against 0.84–0.88 at the 0.90 gate and 0.88–0.90 with a floor
  of 0.88, and a lower floor adds nothing there. On the held-out sets each
  further 0.01 adds about 0.005 any-gold@10 and 0.2 files, and the concept
  precision starts to fall. At 0.87 the concept F1 is higher than at the
  0.90 gate in all five draws on both labelings (strict 0.668–0.712 against
  0.653–0.702).
- **The 0.90 anchor is not sensitive.** With the floor at 0.87, asking for
  a file at 0.88, 0.89, 0.91 or 0.92 instead gives held-out any-gold@10
  0.866, 0.871, 0.873 and 0.876 (0.874 at 0.90) and the same SWE-bench
  scores. `threshold` keeps its value and its meaning: a match, and exit 0.
- **What it costs.** A fifth to a quarter more code files print (1.48 →
  1.77 on SWE-bench, 2.66 → 3.37 on the held-out sets), and on a query with
  a match 19–27 % of the printed files come from the band. Concept strict
  precision falls from 0.666 to 0.648 while recall rises from 0.759 to
  0.829. No request is added.

### Method

- **Draws.** The full draw of §14 and four restricted draws per set. The
  held-out draws re-verify the code files at ≥ 0.80 in the full draw, or
  the five best: 289, 963 and 583 files, 5,979 requests and $1.67 per draw.
  The SWE-bench and concept draws are §14's.
- **Offline arms.** Every rule was replayed from the recorded answers of
  each draw. The release build prints the replay's code results on 327 of
  327 tasks of the full draw, and its document results equal the 0.90 gate
  build's on all 315 localization tasks.
- **Flags and config.** `--threshold` sets `threshold`, `code_floor` and
  `doc_threshold` alike, so an explicit value stays a plain gate; so does a
  configured `threshold` below the floor.

### End to end

The full draw, §14's build → this one, scored over every printed result as
the harness does. The SWE-bench row is the run the v0.3.0 bundle replays
(§11):

| Set | Tasks | Recall@1 | any-gold@10 | all-gold@10 | MRR |
|---|---|---|---|---|---|
| SWE-bench Lite | 50 | 0.760 → 0.780 | 0.860 → 0.900 | 0.860 → 0.900 | 0.810 → 0.835 |
| Public issues | 51 | 0.647 → 0.627 | 0.765 → 0.784 | 0.510 → 0.510 | 0.703 → 0.703 |
| Commit subjects | 107 | 0.636 → 0.645 | 0.785 → 0.794 | 0.449 → 0.523 | 0.702 → 0.710 |
| Issue statements | 107 | 0.897 → 0.888 | 0.981 → 1.000 | 0.570 → 0.664 | 0.936 → 0.941 |
| Held-out, pooled | 265 | 0.743 → 0.740 | 0.860 → 0.875 | 0.509 → 0.577 | 0.797 → 0.802 |

Against 0.2.2 over draws (§12), SWE-bench Lite now averages Recall@1 0.780
(0.728), any-gold@10 0.900 (0.898) and MRR 0.836 (0.808), for 148 requests
per instance instead of 691.

### NanoRTEB at `candidate_cap: 100`, repeated

§14 changed Stage 1 and left the `candidate_cap: 100` run of §8 unrepeated.
Run again on 2026-12-01 with this build for 86.7 M billed input tokens
($3.64, 40,117 responses), all 2,390 queries, nDCG@10 × 100:

| Task | 0.2.2 | This pipeline |
|---|---|---|
| NanoAILACasedocs | 31.3 | 31.0 |
| NanoAILAStatutes | 60.5 | 60.8 |
| NanoApps | 16.3 | 14.5 |
| NanoCUREv1 | 75.0 | 76.6 |
| NanoChatDoctor | 51.4 | 55.1 |
| NanoDS1000 | 90.6 | 88.9 |
| NanoFinQA | 90.7 | 91.0 |
| NanoFinanceBench | 84.3 | 88.3 |
| NanoFreshStack | 47.3 | 47.1 |
| NanoHC3Finance | 57.9 | 62.0 |
| NanoHumanEval | 91.1 | 93.0 |
| NanoLegalSummarization | 70.4 | 71.5 |
| NanoMBPP | 82.3 | 86.0 |
| NanoWikiSQL | 99.3 | 99.8 |
| **Mean** | **67.8** | **69.0** |

Ten tasks rise and four fall. The mean of tasks rises by 1.23 (95 %
bootstrap interval 0.59 to 1.87); 212 queries improve and 199 get worse.
Against this pipeline at defaults (61.9, §14) the deeper pool lifts 13 of
the 14 tasks, by 7.1 on average (NanoDS1000 falls by 0.1); with 0.2.2 it
lifted all 14, by 7.3. 583 reranks over long documents failed on both of
two attempts and fell back to score order (633 requests failed in the 0.2.2
run, §11). The leaderboard rank was not recomputed.

### Limits

- **The rule was shaped on these sets.** The floor's value is where
  SWE-bench recovers, and the rule itself answers the losses a plain gate
  showed on the held-out sets, which are therefore no longer untouched. That
  it keeps every file the gate keeps is structural; that the `top_k` cap
  dropped no gold file and that Recall@1 stays level are measured.
- **Restricted draws depend on the full draw.** A file that drew below 0.80
  there, and is not among its task's five best, is not verified again.
- **Not tested with live agents.** §7's sessions never saw code results at
  0.87–0.89 beside ones at 0.9x. Each line prints its score, and `--help`
  states the rule.
- **Labels.** The concept labels were made by agents, for 12 queries on one
  repository.
