//! Candidates and their Stage 1 rank.
//!
//! Why the rank travels with the candidate: Stage 2 scores every candidate
//! independently, but two code files it scores alike are not equally likely
//! to be the answer — the one Stage 1 ranked higher is, and the code lane's
//! final order uses that (docs/BENCHMARKS.md §14). A rank is a position
//! within the file's own lane, so documents never shift a code file's rank.

use crate::walk::{kind_of, FileKind};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

/// One lane's candidates across variants: each file once with its best rank
/// in any variant's list (0 = first), best rank first, ties in path order.
pub fn union_candidates(variant_lists: &[Vec<String>]) -> Vec<(String, usize)> {
    let mut best: BTreeMap<&str, usize> = BTreeMap::new();
    for list in variant_lists {
        for (rank, file) in list.iter().enumerate() {
            let known = best.entry(file).or_insert(rank);
            *known = rank.min(*known);
        }
    }
    let mut ranked: Vec<(String, usize)> = best
        .into_iter()
        .map(|(file, rank)| (file.to_owned(), rank))
        .collect();
    ranked.sort_by_key(|&(_, rank)| rank);
    ranked
}

/// Candidates supplied by the caller, most likely first: each file once, its
/// rank the number of files of its own kind listed before it.
pub fn in_given_order(files: impl IntoIterator<Item = String>) -> Vec<(String, usize)> {
    let mut seen = HashSet::new();
    let (mut code, mut docs) = (0, 0);
    files
        .into_iter()
        .filter(|file| seen.insert(file.clone()))
        .map(|file| {
            let next = match kind_of(Path::new(&file)) {
                FileKind::Code => &mut code,
                FileKind::Doc => &mut docs,
            };
            *next += 1;
            (file, *next - 1)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn list(files: &[&str]) -> Vec<String> {
        files.iter().map(|f| f.to_string()).collect()
    }

    #[test]
    fn union_keeps_each_file_once_at_its_best_rank() {
        let variants = [list(&["a.rs", "b.rs", "d.rs"]), list(&["c.rs", "a.rs"])];
        assert_eq!(
            union_candidates(&variants),
            [
                ("a.rs".to_string(), 0),
                ("c.rs".to_string(), 0),
                ("b.rs".to_string(), 1),
                ("d.rs".to_string(), 2),
            ]
        );
    }

    #[test]
    fn given_order_ranks_each_kind_on_its_own_and_drops_repeats() {
        let given = list(&["a.rs", "guide.md", "b.rs", "a.rs", "notes.txt"]);
        assert_eq!(
            in_given_order(given),
            [
                ("a.rs".to_string(), 0),
                ("guide.md".to_string(), 0),
                ("b.rs".to_string(), 1),
                ("notes.txt".to_string(), 1),
            ]
        );
    }

    /// Ranked lists as Stage 1 produces them: distinct files, best first.
    fn ranked_list() -> impl Strategy<Value = Vec<String>> {
        prop::collection::hash_set("[a-e]\\.(rs|md)", 0..6)
            .prop_map(|files| files.into_iter().collect::<Vec<_>>())
            .prop_shuffle()
    }

    proptest! {
        #[test]
        fn union_ranks_every_file_at_its_best_position(
            lists in prop::collection::vec(ranked_list(), 0..4),
        ) {
            let union = union_candidates(&lists);
            let mut files: Vec<&String> = lists.iter().flatten().collect();
            files.sort();
            files.dedup();
            prop_assert_eq!(union.len(), files.len());
            for (file, rank) in &union {
                let best = lists.iter().filter_map(|l| l.iter().position(|f| f == file)).min();
                prop_assert_eq!(Some(*rank), best);
            }
            prop_assert!(union.windows(2).all(|pair| pair[0].1 <= pair[1].1));
        }

        #[test]
        fn union_of_a_single_list_is_that_list_in_order(list in ranked_list()) {
            let files: Vec<String> = union_candidates(std::slice::from_ref(&list))
                .into_iter()
                .map(|(file, _)| file)
                .collect();
            prop_assert_eq!(files, list);
        }

        #[test]
        fn given_order_is_idempotent_and_ranks_densely_per_kind(
            files in prop::collection::vec("[a-e]\\.(rs|md)", 0..12),
        ) {
            let ranked = in_given_order(files);
            let again = in_given_order(ranked.iter().map(|(file, _)| file.clone()));
            prop_assert_eq!(&again, &ranked);
            for kind in [FileKind::Code, FileKind::Doc] {
                let ranks: Vec<usize> = ranked.iter()
                    .filter(|(file, _)| kind_of(Path::new(file)) == kind)
                    .map(|&(_, rank)| rank)
                    .collect();
                prop_assert_eq!(&ranks, &(0..ranks.len()).collect::<Vec<_>>());
            }
        }
    }
}
