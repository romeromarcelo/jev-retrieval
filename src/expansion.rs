//! Query variants for Stage 1.
//!
//! Why variants come from the caller, not Jev: Jev is System One — it selects, it
//! does not generate. The repeatable `-k` flag lets a caller widen Stage 1 recall
//! with extra keyword variants, though bare natural-language queries measure
//! better than hand-picked variants (docs/BENCHMARKS.md). The fallback strips
//! English stopwords from the concept so a bare invocation avoids indexing
//! interrogative filler ("where does…"), and remembers the concept's first
//! line: a pasted bug report opens with its title, whose terms Stage 1 weighs
//! above the body's (docs/BENCHMARKS.md §14).

const MAX_VARIANTS: usize = 4;

/// Small, KISS stopword list: interrogative/function words that add BM25
/// noise without narrowing the concept.
const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "at", "be", "by", "code", "do", "does", "for", "from", "happen",
    "happens", "how", "in", "is", "it", "of", "on", "or", "our", "that", "the", "their", "this",
    "to", "we", "what", "when", "where", "which", "who", "why", "with",
];

/// One Stage 1 query: the text whose terms are searched, and the part of it
/// that reads as a title (empty when no part does).
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub text: String,
    pub title: String,
}

/// The Stage 1 query variants: `-k` values pass through untitled (capped at
/// 4), otherwise the stopword-stripped concept is the single variant and its
/// first non-empty line the title.
pub fn variants(concept: &str, keywords: &[String]) -> Vec<Variant> {
    if !keywords.is_empty() {
        return keywords
            .iter()
            .take(MAX_VARIANTS)
            .map(|text| Variant {
                text: text.clone(),
                title: String::new(),
            })
            .collect();
    }
    let first_line = concept.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    vec![Variant {
        text: stripped_or_whole(concept),
        title: stripped_or_whole(first_line),
    }]
}

/// `text` without stopwords, or as it is when it holds nothing else.
fn stripped_or_whole(text: &str) -> String {
    let stripped = strip_stopwords(text);
    if stripped.is_empty() {
        text.to_owned()
    } else {
        stripped
    }
}

fn strip_stopwords(concept: &str) -> String {
    concept
        .split_whitespace()
        .filter(|word| {
            let bare: String = word
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase();
            !STOPWORDS.contains(&bare.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(variants: &[Variant]) -> Vec<&str> {
        variants.iter().map(|v| v.text.as_str()).collect()
    }

    #[test]
    fn keywords_pass_through_untitled_and_capped_at_four() {
        let keywords: Vec<String> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let variants = variants("ignored", &keywords);
        assert_eq!(texts(&variants), ["a", "b", "c", "d"]);
        assert!(variants.iter().all(|v| v.title.is_empty()));
    }

    #[test]
    fn fallback_strips_stopwords() {
        assert_eq!(
            texts(&variants(
                "where does the websocket reconnection happen?",
                &[]
            )),
            ["websocket reconnection"] // "happen?" strips via its bare form
        );
    }

    #[test]
    fn all_stopword_concept_falls_back_to_itself() {
        assert_eq!(texts(&variants("where is it", &[])), ["where is it"]);
    }

    #[test]
    fn title_is_the_first_non_empty_line_without_stopwords() {
        let report = "\n  Reconnect fails on the websocket\n\nTraceback: the socket is closed";
        assert_eq!(
            variants(report, &[]),
            [Variant {
                text: "Reconnect fails websocket Traceback: socket closed".into(),
                title: "Reconnect fails websocket".into(),
            }]
        );
    }
}
