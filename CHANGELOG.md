# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0] - 2026-12-01

Better results for fewer requests: a pasted bug report now costs a quarter
to two fifths of what it did, the right file comes first more often, and
full-corpus document retrieval improves on every benchmark. Evidence for
every entry: docs/BENCHMARKS.md §14 and §15.

| Benchmark | 0.2.2 | 0.3.0 |
|---|---|---|
| SWE-bench Lite, Recall@1 / any-gold@10 / MRR (means of draws) | 0.728 / 0.898 / 0.808 | 0.780 / 0.900 / 0.836 |
| SWE-bench Lite, requests and bill per instance | 691, $0.168 | 148, $0.040 |
| Held-out localization (265 tasks, one draw), Recall@1 / any-gold@10 | 0.679 / 0.849 | 0.740 / 0.875 |
| BEIR SciFact, nDCG@10 | 0.778 | 0.802 |
| BEIR NFCorpus, nDCG@10 | 0.363 | 0.395 |
| NanoRTEB Retrieval, mean nDCG@10 (defaults / `candidate_cap: 100`) | 60.5 / 67.8 | 61.9 / 69.0 |
| NanoRTEB Reranking, mean nDCG@10 | 79.0 | 79.0 (identical rankings) |

### Changed

- Stage 1 weighs the query: a repeated term counts more, with saturation
  (`bm25_k3`), and the terms of the query's first line count more still
  (`title_boost`). The code lane also scores each file's best 100-line
  window (`window_weight`). Over 565 localization queries the gold file is
  among the 30 code candidates on 0.929 instead of 0.894.
- The document lane matches Snowball (English) stems and expands the query
  once from its ten best documents (`doc_feedback_weight`). BEIR nDCG@10
  rises from 0.778 to 0.802 on SciFact and from 0.363 to 0.395 on NFCorpus,
  and NanoRTEB Retrieval at defaults from 60.5 to 61.9.
- Code results are ordered without a rerank request, from the answers
  verification already has and each file's Stage 1 rank (`code_rank_prior`).
  In `--json`, `rank_probability` is now always `null` for code files.
  Documents keep their listwise rerank.
- A code match brings along the code files just under the gate
  (`code_floor`, 0.87). A code file scoring at least 0.90 still decides
  whether there is a match (exit 0); code files scoring 0.87 to 0.90 now
  print with it, because the right file often scores just under the gate
  beside a wrong one above it. A query with no code file at 0.90 prints up
  to three flagged guesses, as before (exit 1 unless a document matches).
  As means of five draws over code results, any-gold@10 rises from 0.864 to
  0.900 on SWE-bench Lite and from 0.851 to 0.874 on 265 held-out tasks,
  with no task losing a gold file; a fifth to a quarter more code files
  print. The stderr line printed when documents appear now reads `kept at
  score >= 0.87`. `--threshold` sets all three gates, so an explicit value,
  even 0.90, is a plain gate without the band below it.
- `--candidates` reads its file most likely first: a file's position is its
  Stage 1 rank, and a path listed twice is verified once.
- **Breaking (library API):** `bm25::Bm25Index::build` and
  `build_from_files` take a `bm25::Ranker` and `expansion::Variant`s, and
  `top` takes a variant's index. `expansion::variants` returns `Variant`s.
  `candidates::union_candidates` returns each file with its rank and takes
  no grep hits. `rerank::rank_kept` and `jev::questions::listwise_rank` lose
  their `any_doc` argument.

### Removed

- **Breaking:** the `git grep` union, with `--no-grep-union`, the
  `git_grep_union` config key (a config file that still sets it is now
  rejected), `candidates::spawn_git_grep` and `candidates::git_grep_hits`.
  On a pasted bug report its comma-split pieces matched most of a
  repository: over four times the requests on SWE-bench Lite, for one gold
  file in 50 that the new Stage 1 ranking does not reach.

### Added

- Config keys `bm25_k3`, `title_boost`, `window_weight`,
  `doc_feedback_weight`, `code_rank_prior` and `code_floor`;
  `config::Config::ranker`, `candidates::in_given_order`,
  `rerank::order_code`, `verify::keep_gate` and
  `verify::FileVerdict::file_score`.
- Replay bundles of this release's SWE-bench Lite, BEIR and NanoRTEB runs,
  attached to it with their SHA-256 checksums (benchmarks/README.md,
  docs/BENCHMARKS.md §11). The v0.2.2 bundles replay only that release.

## [0.2.2] - 2026-10-12

### Added

- `JEVR_OFFLINE=1` makes a request missing from the response cache fail
  instead of reaching the network, so a replay never bills; `JEVR_DEBUG=1`
  still counts the miss.
- Benchmark harnesses for SWE-bench Lite (`benchmarks/swebench.py`) and
  HAKARI-Bench NanoRTEB (`benchmarks/rteb.py`), next to the BEIR `run.py`.
  Each keeps its own response cache in `benchmarks/cache/` and reports
  billed requests and warnings. `--offline` replays a published bundle, or
  prices an experiment before it runs; `--spotcheck` re-sends a seeded random
  sample live and compares every answer with the bundle's.
- Replay bundles for all three benchmarks, attached to this release with
  their SHA-256 checksums (benchmarks/README.md, docs/BENCHMARKS.md §11).

### Changed

- SWE-bench Lite re-measured on the current pipeline, now replayable:
  Recall@1 0.720, any-gold@10 0.900, all-gold@10 0.900, MRR 0.810 (2026-09-20:
  0.760 / 0.900 / 0.900 / 0.827).

## [0.2.1] - 2026-10-11

### Changed

- A cache hit refreshes the entry's modification time (at most once a day),
  so `find ~/.cache/jevr -name '*.json' -mtime +N -delete` prunes only entries
  unused for N days (docs/GUIDE.md). Output and cache keys are unchanged, and
  warm-query latency is unchanged within noise.

### Fixed

- A stalled connection could hang a query indefinitely because the HTTP client
  set no timeouts. A 10 s read timeout (per socket read, the official SDKs'
  default) now ends every stall, and the request is retried like any other
  transport error. Request bodies and cache keys are unchanged.

## [0.2.0] - 2026-10-11

### Changed

- Stage 1 is ~4× faster with ~3× less memory, and its output is
  byte-identical. BM25 keeps postings only for query terms, tokenizes without
  per-token allocations and scans files on every core. `git grep` runs in the
  background, limited to searchable extensions. On a 4k-file repo, a warm
  query now takes 0.20 s instead of 0.86 s (docs/BENCHMARKS.md §9).
- On mixed corpora the code and document reranks now run concurrently, so a
  cold query pays one round trip instead of two (0.68 s → 0.42 s).
- Dropped the unused rustls stack. reqwest always selected native-tls, so TLS
  behavior is unchanged and the binary is 21% smaller.
- **Breaking (library API):** `bm25::Bm25Index::build` and `build_from_files`
  now take the query variants. `candidates::git_grep_hits` now joins a search started by
  the new `candidates::spawn_git_grep`.

### Added

- `bm25::for_each_token`, `walk::CODE_EXTENSIONS`, `walk::DOC_EXTENSIONS`.

## [0.1.1] - 2026-09-23

### Added

- API documentation for every public item (module declarations, request
  windowing constants, wire-format types, question builders, client entry
  points), completing docs.rs coverage of the public surface.

### Changed

- crates.io keywords: replaced `grep` with `jev` so the crate surfaces on the
  ecosystem keyword page; the grep-shaped interface remains described in the
  crate description and README.

## [0.1.0] - 2026-09-22

First public release, published to [crates.io](https://crates.io/crates/jevr).

### Added

- Three-stage concept-to-files retrieval pipeline: local stateless BM25
  candidates (code-aware tokenizer, per-kind indexes, git-grep union),
  concurrent TypeSafe Jev verification over overlapping 100/20-line windows,
  and a listwise rerank per result lane.
- Dual-lane search over source code **and** plain-text documents (md, rst,
  txt, html, org, tex, ...), each lane with its own calibrated question set,
  threshold (0.90 code / 0.60 documents), rerank, and `top_k` cap.
- Grep-shaped CLI: positional query + optional PATH (directory or single
  file), grep-honest exit codes (`0` matches, `1` none above threshold, `2`
  error), and `--paths-only` / `--snippets` / `--json` output modes.
- Client-side response cache under `~/.cache/jevr/`, keyed by
  sha256(request body) so entries can never go stale; warm repeats are free
  and bill zero network requests.
- Configuration via `.jevr.yaml` / `~/.config/jevr.yaml` / CLI flags, with
  every default a measured, benchmark-derived operating point.
- Claude Code skill and plugin (`./install.sh`,
  `/plugin install jevr@jevr`) teaching agents to use `jevr` for
  conceptual searches.
- Reproducible BEIR benchmark harness (`benchmarks/`) and the full evidence
  record (`docs/BENCHMARKS.md`): 0.900 any-gold@10 on SWE-bench Lite file
  localization, nDCG@10 0.778 on BEIR SciFact and 0.363 on NFCorpus.

[Unreleased]: https://github.com/romeromarcelo/jev-retrieval/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/romeromarcelo/jev-retrieval/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/romeromarcelo/jev-retrieval/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/romeromarcelo/jev-retrieval/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/romeromarcelo/jev-retrieval/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/romeromarcelo/jev-retrieval/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/romeromarcelo/jev-retrieval/releases/tag/v0.1.0
