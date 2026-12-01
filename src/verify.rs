//! Stage 2: precision-oriented verification.
//!
//! Why fully concurrent: server latency is 0.3–0.8 s per request independent of batch
//! size up to the 24-window/24 KB caps, so total wall time ≈ ceil(batches /
//! concurrency) × 0.8 s. Why max(window, file) scoring: a file can be relevant while
//! no single window is; the extra whole-file Noul rides the same request for free
//! (questions are parallel; output tokens are free). Why failures degrade: one rare
//! transient must not cost the other files' results.

use crate::jev::{client::JevClient, questions, schemas::*};
use crate::walk::FileKind;
use crate::windows::{window_batches, windows, CodeWindow};
use futures::{stream, StreamExt};
use serde_json::json;
use std::collections::BTreeMap;

/// One request-sized unit of work: ≤24 windows / ≤24 KB from a single file.
/// The kind selects the question set: code membership vs document coverage.
pub struct WindowBatch {
    pub file: String,
    pub kind: FileKind,
    pub windows: Vec<CodeWindow>,
}

/// Split one file's text into request-sized batches of overlapping windows.
pub fn build_batches(file: &str, kind: FileKind, text: &str) -> Vec<WindowBatch> {
    let all = windows(text);
    window_batches(&all)
        .into_iter()
        .map(|chunk| WindowBatch {
            file: file.to_owned(),
            kind,
            windows: chunk.to_vec(),
        })
        .collect()
}

/// Final per-file result after aggregating every batch of that file.
#[derive(serde::Serialize)]
pub struct FileVerdict {
    pub file: String,
    /// max(window nouls, file noul) across all batches.
    pub score: f64,
    /// Highest whole-file answer across all batches. With the best window's
    /// answer it orders the code lane: their sum separates files that `score`,
    /// the larger of the two, ties.
    #[serde(skip)]
    pub file_score: f64,
    /// (start_line, end_line, noul) of the best-scoring window, for --snippets.
    pub best_window: Option<(usize, usize, f64)>,
    /// Snippet text of the best-scoring window.
    pub best_snippet: Option<String>,
    /// Set only when every batch for the file failed.
    pub error: Option<String>,
}

/// The score a lane's files must reach to print. A file at or above `gate`
/// is a match and brings along every file down to `floor`; with no match the
/// answer is `gate`, which no file reaches, so the lane falls back to its
/// best guesses exactly as a plain gate would. A `floor` above `gate` is a
/// plain gate.
pub fn keep_gate(scores: impl IntoIterator<Item = f64>, gate: f64, floor: f64) -> f64 {
    if scores.into_iter().any(|score| score >= gate) {
        floor.min(gate)
    } else {
        gate
    }
}

struct BatchOutcome {
    file: String,
    score: f64,
    file_score: f64,
    best: Option<(usize, usize, f64, String)>,
    error: Option<String>,
}

/// Verify all batches concurrently; per-batch failures degrade to warnings and
/// an errored verdict only when a file has no successful batch at all.
pub async fn verify_files(
    client: &JevClient,
    model: &str,
    concept: &str,
    batches: Vec<WindowBatch>,
    concurrency: usize,
) -> Vec<FileVerdict> {
    let outcomes: Vec<BatchOutcome> = stream::iter(batches)
        .map(|batch| async move { run_batch(client, model, concept, batch).await })
        .buffer_unordered(concurrency.max(1))
        .collect()
        .await;
    aggregate(outcomes)
}

async fn run_batch(
    client: &JevClient,
    model: &str,
    concept: &str,
    batch: WindowBatch,
) -> BatchOutcome {
    // Per-kind builders: code files keep the measured membership questions and
    // the `code` state key byte-for-byte; documents get coverage phrasing under
    // a `text` key so the instructions stay literally true about their state.
    let is_doc = batch.kind == FileKind::Doc;
    let window_question: fn(usize) -> Question = if is_doc {
        questions::doc_window_membership
    } else {
        questions::window_membership
    };
    let file_question: fn() -> Question = if is_doc {
        questions::doc_file_membership
    } else {
        questions::file_membership
    };
    let content_key = if is_doc { "text" } else { "code" };
    let mut questions: BTreeMap<String, Question> = batch
        .windows
        .iter()
        .enumerate()
        .map(|(i, _)| (format!("window_{i}"), window_question(i)))
        .collect();
    // The file-level question is asked twice and averaged: identical questions
    // in one request return independent draws (measured Δ 0.01–0.03 between
    // draws), so averaging two cuts threshold-adjacent flicker by √2 for ~60
    // input tokens.
    questions.insert("file".into(), file_question());
    questions.insert("file_b".into(), file_question());
    let request = JevRequest {
        state: json!({
            "concept": concept,
            "file": batch.file,
            "windows": batch.windows.iter().enumerate().map(|(i, w)| json!({
                "id": format!("window_{i}"),
                "start_line": w.start,
                "end_line": w.end,
                content_key: w.snippet,
            })).collect::<Vec<_>>(),
        }),
        model: model.into(),
        questions,
    };
    match client.system_one(&request).await {
        Ok(resp) => into_outcome(batch, &resp),
        Err(e) => BatchOutcome {
            file: batch.file,
            score: 0.0,
            file_score: 0.0,
            best: None,
            error: Some(e.to_string()),
        },
    }
}

fn into_outcome(batch: WindowBatch, resp: &JevResponse) -> BatchOutcome {
    let noul = |key: &str| match resp.answers.get(key) {
        Some(Answer::Noul { noul }) => *noul,
        _ => 0.0,
    };
    let mut best: Option<(usize, usize, f64, String)> = None;
    for (i, window) in batch.windows.iter().enumerate() {
        let p = noul(&format!("window_{i}"));
        if best.as_ref().is_none_or(|(_, _, b, _)| p > *b) {
            best = Some((window.start, window.end, p, window.snippet.clone()));
        }
    }
    let window_best = best.as_ref().map_or(0.0, |(_, _, p, _)| *p);
    let file_score = (noul("file") + noul("file_b")) / 2.0;
    BatchOutcome {
        file: batch.file,
        score: window_best.max(file_score),
        file_score,
        best,
        error: None,
    }
}

fn aggregate(outcomes: Vec<BatchOutcome>) -> Vec<FileVerdict> {
    let mut per_file: BTreeMap<String, FileVerdict> = BTreeMap::new();
    for outcome in outcomes {
        if let Some(error) = &outcome.error {
            eprintln!("jevr: warning: {}: {error}", outcome.file);
        }
        let verdict = per_file
            .entry(outcome.file.clone())
            .or_insert_with(|| FileVerdict {
                file: outcome.file.clone(),
                score: 0.0,
                file_score: 0.0,
                best_window: None,
                best_snippet: None,
                error: None,
            });
        match outcome.error {
            Some(error) => {
                // Record the failure; overwritten below if any batch succeeds.
                if verdict.best_window.is_none() {
                    verdict.error = Some(error);
                }
            }
            None => {
                verdict.error = None;
                verdict.score = verdict.score.max(outcome.score);
                verdict.file_score = verdict.file_score.max(outcome.file_score);
                if let Some((start, end, p, snippet)) = outcome.best {
                    if verdict.best_window.is_none_or(|(_, _, b)| p > b) {
                        verdict.best_window = Some((start, end, p));
                        verdict.best_snippet = Some(snippet);
                    }
                }
            }
        }
    }
    per_file.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_match_brings_along_the_files_down_to_the_floor() {
        assert_eq!(keep_gate([0.93, 0.88, 0.40], 0.90, 0.87), 0.87);
    }

    #[test]
    fn without_a_match_the_floor_keeps_nothing() {
        assert_eq!(keep_gate([0.89, 0.88, 0.40], 0.90, 0.87), 0.90);
        assert_eq!(keep_gate([], 0.90, 0.87), 0.90);
    }

    /// A score, gate or floor: any probability, or one on the grid of means
    /// of two two-decimal answers, where scores meet a gate exactly.
    fn score() -> impl Strategy<Value = f64> {
        prop_oneof![
            0.0..=1.0f64,
            (0u32..=200).prop_map(|halves| f64::from(halves) / 200.0),
        ]
    }

    proptest! {
        #[test]
        fn a_floor_only_adds_files_to_what_a_plain_gate_keeps(
            scores in prop::collection::vec(score(), 0..12),
            gate in score(),
            floor in score(),
        ) {
            let keep = keep_gate(scores.iter().copied(), gate, floor);
            let kept = |from: f64| scores.iter().filter(|score| **score >= from).count();
            // Every file a plain gate keeps still prints, none under the
            // lower of floor and gate does, and the lane has matches exactly
            // when a plain gate finds one.
            prop_assert!(keep <= gate);
            prop_assert!(keep >= floor.min(gate));
            prop_assert_eq!(kept(keep) == 0, kept(gate) == 0);
            // A match prints every file from the floor up.
            if kept(gate) > 0 {
                prop_assert_eq!(kept(keep), kept(floor.min(gate)));
            }
        }
    }
}
