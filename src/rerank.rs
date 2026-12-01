//! Stage 3: final ordering, one rule per lane.
//!
//! Why code needs no request: the answers Stage 2 already paid for, plus the
//! file's Stage 1 rank, put the right file first more often than a listwise
//! Choice over file heads does (docs/BENCHMARKS.md §14). The gate's score is
//! the larger of a file's best-window and whole-file answers and ties near
//! 1.0; their sum does not, and the rank settles what is left.
//!
//! Why documents keep a listwise Choice on top of the Noul scores: the two
//! signals are complementary — the per-file Nouls calibrate keep/drop against
//! the lane threshold but under-resolve order near the top, while one
//! listwise Choice ranks the whole kept set in a single ~0.3 s call. The same
//! request-free ordering measured below it on documents. The API allows ≤255
//! options per Choice; kept sets are ≤30, far inside the limit.

use crate::jev::{client::JevClient, questions, schemas::*};
use crate::verify::FileVerdict;
use serde_json::json;
use std::collections::HashMap;

/// Order code files in place, best first: by best-window answer + whole-file
/// answer − `prior` × ln(1 + Stage 1 rank), equal keys in Stage 1 order.
/// `stage1_rank` holds every file of `lane`.
pub fn order_code(lane: &mut [FileVerdict], stage1_rank: &HashMap<&str, usize>, prior: f64) {
    let rank = |v: &FileVerdict| stage1_rank[v.file.as_str()];
    let key = |v: &FileVerdict| {
        v.best_window.map_or(0.0, |window| window.2) + v.file_score
            - prior * (rank(v) as f64).ln_1p()
    };
    lane.sort_by(|a, b| key(b).total_cmp(&key(a)).then(rank(a).cmp(&rank(b))));
}

/// One Choice over all kept documents; returns (path, rank probability) sorted
/// descending. `kept` pairs each path with a ~25-line head snippet for state.
pub async fn rank_kept(
    client: &JevClient,
    model: &str,
    concept: &str,
    kept: &[(String, String)],
) -> anyhow::Result<Vec<(String, f64)>> {
    let request = JevRequest {
        state: json!({
            "concept": concept,
            "files": kept.iter().enumerate().map(|(i, (path, head))| json!({
                "id": format!("f{i}"), "path": path, "head": head,
            })).collect::<Vec<_>>(),
        }),
        model: model.into(),
        questions: [(
            "rank".to_string(),
            questions::listwise_rank((0..kept.len()).map(|i| format!("f{i}"))),
        )]
        .into(),
    };
    let resp = client.system_one(&request).await?;
    let Some(Answer::Choice { probabilities, .. }) = resp.answers.get("rank") else {
        anyhow::bail!("expected choice answer for rank");
    };
    let mut ranked: Vec<_> = kept
        .iter()
        .enumerate()
        .map(|(i, (path, _))| {
            let p = probabilities.get(&format!("f{i}")).copied().unwrap_or(0.0);
            (path.clone(), p)
        })
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(ranked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// A file's (best-window answer if any window was answered, whole-file
    /// score).
    type Answers = (Option<f64>, f64);

    /// The files of a code lane, numbered as listed, in the order
    /// `order_code` leaves them; `ranks` holds each file's Stage 1 rank.
    fn ordered(answers: &[Answers], ranks: &[usize], prior: f64) -> Vec<usize> {
        let mut lane: Vec<FileVerdict> = (0..answers.len())
            .map(|file| FileVerdict {
                file: format!("{file}.rs"),
                score: answers[file].0.unwrap_or(0.0).max(answers[file].1),
                file_score: answers[file].1,
                best_window: answers[file].0.map(|answer| (1, 100, answer)),
                best_snippet: None,
                error: None,
            })
            .collect();
        let names: Vec<String> = lane.iter().map(|v| v.file.clone()).collect();
        let stage1_rank = names.iter().map(String::as_str).zip(ranks.iter().copied());
        order_code(&mut lane, &stage1_rank.collect(), prior);
        let number = |v: &FileVerdict| v.file.trim_end_matches(".rs").parse().unwrap();
        lane.iter().map(number).collect()
    }

    #[test]
    fn the_sum_of_answers_orders_what_the_gate_score_ties() {
        let answers = [(Some(0.97), 0.20), (Some(0.97), 0.95)];
        assert_eq!(ordered(&answers, &[0, 1], 0.05), [1, 0]);
    }

    #[test]
    fn stage1_rank_settles_a_near_tie_but_not_a_clear_lead() {
        let near = [(Some(0.95), 0.90), (Some(0.97), 0.90)];
        assert_eq!(ordered(&near, &[0, 1], 0.05), [0, 1]);
        let clear = [(Some(0.91), 0.40), (Some(0.97), 0.90)];
        assert_eq!(ordered(&clear, &[0, 1], 0.05), [1, 0]);
    }

    /// A verified file as Stage 2 reports it and Stage 1 ranked it: Jev
    /// answers in two decimals, the whole-file score is the mean of two, and
    /// files of different variants may share a rank.
    fn file() -> impl Strategy<Value = (Answers, usize)> {
        let answer = (0u32..=100).prop_map(|hundredths| f64::from(hundredths) / 100.0);
        let file_score = (0u32..=200).prop_map(|halves| f64::from(halves) / 200.0);
        ((prop::option::of(answer), file_score), 0usize..6)
    }

    proptest! {
        #[test]
        fn order_is_a_permutation_that_never_puts_a_dominated_file_first(
            files in prop::collection::vec(file(), 0..12),
            prior in prop_oneof![Just(0.0), 0.0f64..2.0],
        ) {
            let (answers, ranks): (Vec<Answers>, Vec<usize>) = files.into_iter().unzip();
            let order = ordered(&answers, &ranks, prior);
            let mut sorted = order.clone();
            sorted.sort_unstable();
            prop_assert_eq!(sorted, (0..answers.len()).collect::<Vec<_>>());
            // A file ranked no worse by Stage 1 and answered no lower on
            // either question, and better on one of the three, never prints
            // after the other.
            let signals = |file: usize| {
                (answers[file].0.unwrap_or(0.0), answers[file].1, ranks[file])
            };
            for (at, &later) in order.iter().enumerate() {
                for &earlier in &order[..at] {
                    let (a, b) = (signals(later), signals(earlier));
                    let dominates = a.0 >= b.0 && a.1 >= b.1 && a.2 <= b.2 && a != b;
                    prop_assert!(!dominates, "{later} dominates {earlier} in {order:?}");
                }
            }
        }
    }
}
