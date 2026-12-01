//! jevr (Jev Retrieval): three-stage concept-to-files retrieval.
//!
//! Stage 1 ranks recall-oriented candidates locally (BM25, one index per
//! lane); Stage 2 uses TypeSafe Jev for precision-oriented verification, and
//! Stage 3 orders each lane: code from the answers it already has, documents
//! with one listwise ranking.

/// Stage 1: one BM25 ranking per lane — code by subtoken-aware tokens and
/// its best window, documents by stems with query feedback.
pub mod bm25;
/// Stage 1: each lane's candidates across query variants, with their rank.
pub mod candidates;
/// All tunables in one struct; precedence defaults < YAML < CLI flags.
pub mod config;
/// Stage 1: query keyword-variant expansion feeding the BM25 passes.
pub mod expansion;
/// TypeSafe Jev API layer: client, question builders, wire schemas.
pub mod jev;
/// Output renderers: `path:start-end  score`, `--snippets`, `--json`.
pub mod output;
/// Stage 3: final order per lane; only documents ask a listwise Choice.
pub mod rerank;
/// Stage 2: concurrent per-file verification against Noul questions.
pub mod verify;
/// Gitignore-aware walk and the code/document `FileKind` split.
pub mod walk;
/// 100/20-line windowing under the 24-window / 24 KB request envelope.
pub mod windows;
