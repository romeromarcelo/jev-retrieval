//! Configuration-driven design: all tunables in one struct.
//!
//! Precedence: defaults < YAML file (.jevr.yaml in the searched repo
//! root, else ~/.config/jevr.yaml) < CLI flags. Defaults are the
//! measured operating points (docs/BENCHMARKS.md), and the model is
//! PINNED — calibration shifts between Jev versions would silently
//! invalidate the thresholds.

use crate::bm25::Ranker;
use crate::walk::FileKind;
use anyhow::{Context, Result};
use std::path::Path;

/// Every tunable in one place, deserialized with `deny_unknown_fields` so a
/// typo in a YAML key fails loudly instead of silently keeping a default.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Pinned, not jev-latest: threshold calibration is version-specific.
    pub model: String,
    /// A code file with score ≥ threshold is a match. The pipeline takes the
    /// max over every window of a file plus a whole-file Noul, which inflates
    /// scores relative to a single whole-file judgment; the measured
    /// operating plateau is 0.85–0.92 with the optimum at 0.90
    /// (docs/BENCHMARKS.md).
    pub threshold: f64,
    /// Once a code file reaches `threshold`, code files down to this score
    /// print with it; with none at `threshold` the lane falls back to its
    /// best guesses unchanged. The right file often scores just under the
    /// gate beside a wrong one above it: over five draws 0.87 raises
    /// any-gold@10 from 0.864 to 0.900 on SWE-bench Lite and from 0.851 to
    /// 0.874 on 265 held-out tasks without losing a task, where a plain 0.87
    /// gate trades away the guesses of queries nothing answers confidently
    /// (docs/BENCHMARKS.md §15). A value above `threshold` is a plain gate.
    pub code_floor: f64,
    /// Keep documents (FileKind::Doc) with score ≥ doc_threshold. The 0.90 code
    /// threshold over-rejects prose: on BEIR SciFact/NFCorpus (623 queries) it
    /// left 45–65% of queries with an empty kept set. Counting the empty-lane
    /// fallback, macro-F1 is flat from 0.35 to 0.65 on both datasets and 0.60
    /// sits within 0.02 of its peak (docs/BENCHMARKS.md). 0.60 keeps "more likely
    /// relevant than not" semantics above the Noul 0.5 coin-flip floor. An
    /// explicit --threshold overrides both thresholds and `code_floor`.
    pub doc_threshold: f64,
    /// Code-lane ordering: code files sort by best-window answer + whole-file
    /// answer − code_rank_prior × ln(1 + Stage 1 rank), with no rerank
    /// request. The sum resolves files the gate's max ties, and the prior
    /// lets the file Stage 1 preferred win a near-tie. A listwise rerank of
    /// the same verification answers puts the right file first on 0.698 of
    /// 315 localization queries, this order on 0.746; on concept queries
    /// nDCG@10 is 0.785 against 0.818. 0.03 and 0.05 score alike and 0.08
    /// lower (docs/BENCHMARKS.md §14). 0 orders by the answers alone.
    pub code_rank_prior: f64,
    /// Document-lane ordering fusion: documents sort by
    /// score + doc_rank_weight × rank_probability. A single listwise Choice
    /// is winner-take-all — sharp when one file holds the answer
    /// (SciFact-style queries) but poorly resolved below the winner when many
    /// documents are relevant. Fusing the calibrated verify score with the
    /// rerank probability measured +0.007 SciFact nDCG@10 and +0.002
    /// NFCorpus, flat across w ∈ [0.5, 2.0] (docs/BENCHMARKS.md); w = 1.0 is
    /// the plateau center. 0 disables fusion (pure score order for documents).
    pub doc_rank_weight: f64,
    /// Stage 1 per-variant cap, applied before the candidate union.
    pub candidate_cap: usize,
    /// Concurrent Stage 2 requests. Measured on the heaviest benchmark query:
    /// 12.6 s at 8, 3.7 s at 32, plateau by 32–48, no 429s observed — the
    /// server tolerates many in-flight requests.
    pub concurrency: usize,
    /// When nothing clears the threshold, return this many best-scoring
    /// verdicts marked `fallback` instead of silence (0 disables). Out-of-
    /// envelope queries (bug reports) often score everything below threshold
    /// while still ranking the right file first.
    pub empty_fallback: usize,
    /// Output cap, applied per result lane (code and documents) in every
    /// output mode.
    pub top_k: usize,
    /// Max lines printed per snippet in --snippets (the full window stays in
    /// --json). Windows run up to 100 lines, and agent harnesses truncate long
    /// tool output wholesale: two document results measured 22 KB / 189 lines,
    /// so ten would silently lose the tail. 25 lines matches the rerank head
    /// size — enough to judge relevance and harvest symbols for grep.
    pub snippet_lines: usize,
    /// BM25 term-frequency saturation. Code-search tuning evidence puts the
    /// useful grid at k1 ∈ [0.7, 1.3] (Zhang et al., NLP4Prog 2021).
    pub bm25_k1: f64,
    /// BM25 length normalization; grid b ∈ [0.7, 1.0] for code corpora.
    pub bm25_b: f64,
    /// Saturation of a term's frequency in the query: a term the query
    /// repeats c times weighs c·(k3+1)/(c+k3). A bug report repeats what it
    /// is about; 0 counts every term once.
    pub bm25_k3: f64,
    /// Weight added to the terms of the query's first line, a bug report's
    /// title. With bm25_k3 and window_weight it puts the gold file in Stage
    /// 1's top 5 on 0.74 of the 250 SWE-bench Lite instances outside the
    /// gate's sample, up from 0.63 (docs/BENCHMARKS.md §14). In a one-line
    /// query every term gets it alike.
    pub title_boost: f64,
    /// Code lane only: share of a file's best 100-line window BM25 added to
    /// its score, so one dense region out-ranks scattered mentions. Measured
    /// null on documents, which keep 0 (docs/BENCHMARKS.md §14).
    pub window_weight: f64,
    /// Document lane only: weight of the 10 feedback terms a query's 10 best
    /// documents add to it, the original terms keeping the rest. 0.1 raised
    /// BEIR NFCorpus nDCG@10 0.377 → 0.395 at no cost to SciFact; at 0.2
    /// NanoRTEB's candidates already get worse, and any feedback loses gold
    /// files on code (docs/BENCHMARKS.md §14). 0 disables it.
    pub doc_feedback_weight: f64,
    /// Client-side Jev response cache under ~/.cache/jevr/ (TypeSafe
    /// bills identical resent states in full — no server-side caching exists).
    /// Keys include file content, so entries never go stale; disable with
    /// --no-cache when a fresh draw is wanted despite identical inputs.
    pub cache: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            model: "jev-1.13.0".into(),
            threshold: 0.90,
            code_floor: 0.87,
            doc_threshold: 0.60,
            code_rank_prior: 0.05,
            doc_rank_weight: 1.0,
            candidate_cap: 30,
            concurrency: 32,
            empty_fallback: 3,
            top_k: 10,
            snippet_lines: 25,
            bm25_k1: 1.2,
            bm25_b: 0.75,
            bm25_k3: 2.0,
            title_boost: 3.0,
            window_weight: 0.5,
            doc_feedback_weight: 0.1,
            cache: true,
        }
    }
}

impl Config {
    /// Load defaults overlaid with the first YAML file found: an explicit
    /// --config path (required to exist), the repo-root dotfile, or the
    /// user-level config.
    pub fn load(repo_root: &Path, explicit: Option<&Path>) -> Result<Self> {
        if let Some(path) = explicit {
            return Self::from_yaml(path);
        }
        let repo_file = repo_root.join(".jevr.yaml");
        if repo_file.exists() {
            return Self::from_yaml(&repo_file);
        }
        if let Some(home) = std::env::var_os("HOME") {
            let user_file = Path::new(&home).join(".config/jevr.yaml");
            if user_file.exists() {
                return Self::from_yaml(&user_file);
            }
        }
        Ok(Self::default())
    }

    /// Stage 1 scoring of one lane. The lanes differ where the measurements
    /// did: code scores its best window and matches exact tokens, documents
    /// match stems and expand the query from their own best results.
    pub fn ranker(&self, kind: FileKind) -> Ranker {
        let code = kind == FileKind::Code;
        Ranker {
            k1: self.bm25_k1,
            b: self.bm25_b,
            k3: self.bm25_k3,
            title_boost: self.title_boost,
            window_weight: if code { self.window_weight } else { 0.0 },
            stem: !code,
            feedback_weight: if code { 0.0 } else { self.doc_feedback_weight },
        }
    }

    fn from_yaml(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read config {}", path.display()))?;
        serde_yaml::from_str(&text).with_context(|| format!("parse config {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_measured_operating_points() {
        let config = Config::default();
        assert_eq!(config.model, "jev-1.13.0");
        assert_eq!(config.threshold, 0.90);
        assert_eq!(config.code_floor, 0.87);
        assert_eq!(config.doc_threshold, 0.60);
        assert_eq!(config.code_rank_prior, 0.05);
        assert_eq!(config.doc_rank_weight, 1.0);
        assert_eq!(config.candidate_cap, 30);
        assert_eq!(config.concurrency, 32);
        assert_eq!(config.empty_fallback, 3);
        assert_eq!(config.snippet_lines, 25);
        assert_eq!(config.bm25_k3, 2.0);
        assert_eq!(config.title_boost, 3.0);
        assert_eq!(config.window_weight, 0.5);
        assert_eq!(config.doc_feedback_weight, 0.1);
        assert!(config.cache);
    }

    #[test]
    fn each_lane_gets_only_its_measured_refinements() {
        let config = Config::default();
        let (code, docs) = (config.ranker(FileKind::Code), config.ranker(FileKind::Doc));
        assert_eq!(
            (code.window_weight, code.stem, code.feedback_weight),
            (0.5, false, 0.0)
        );
        assert_eq!(
            (docs.window_weight, docs.stem, docs.feedback_weight),
            (0.0, true, 0.1)
        );
    }

    #[test]
    fn yaml_overlay_replaces_only_present_fields() {
        let dir = std::env::temp_dir().join(format!("jevr-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".jevr.yaml"), "threshold: 0.7\n").unwrap();
        let config = Config::load(&dir, None).unwrap();
        assert_eq!(config.threshold, 0.7);
        assert_eq!(config.model, "jev-1.13.0");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
