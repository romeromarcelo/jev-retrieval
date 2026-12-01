//! Eager in-memory BM25 Stage 1 backend (Lucene variant, code tokenizer).
//!
//! Why hand-rolled rather than tantivy or the `bm25` crate: at repo scale
//! (≤ ~6 k whole-file docs) an inverted-index engine solves problems we don't
//! have — tantivy hardcodes k1/b (`src/query/bm25.rs`) and adds 50 direct
//! deps, while eager scoring over in-RAM counts is microseconds per query
//! and the cold cost is file I/O + tokenization, not scoring. Why the Lucene
//! formula: variant choice is statistically indistinguishable (Kamphuis et
//! al., ECIR 2020) and the Lucene IDF `ln(1 + (N−df+0.5)/(df+0.5))` cannot go
//! negative on near-universal code tokens (`self`, `return`). What does
//! matter for code retrieval is tokenization — camelCase/snake_case subtoken
//! splitting is the measured lever (Zhang et al., NLP4Prog 2021) — so the
//! tokenizer emits each identifier's subtokens plus the whole identifier.
//! Path tokens are indexed with the content: file paths are strong signals
//! for file-level localization (arXiv:2607.11046).
//!
//! Three measured refinements sit on top of plain BM25, each switched per
//! lane by a [`Ranker`] because each helps one file kind and not the other
//! (docs/BENCHMARKS.md §14):
//!
//! - **Query weights.** A term counts for more when the query repeats it
//!   (saturating, k3) and when the query's title names it: a pasted bug
//!   report says what it is about first, then quotes code at length.
//! - **Best window (code).** A file also earns part of the score of its best
//!   100-line window, cut on Stage 2's grid up to the file's last token, so
//!   one dense region out-ranks the same terms scattered over a long file.
//! - **Stems and feedback (documents).** Prose matches on Snowball stems, and
//!   the query is expanded once with the strongest terms of its own best
//!   documents. Both lose gold files on code, where identifiers are exact.

use crate::expansion::Variant;
use crate::windows::{OVERLAP, WINDOW};
use rust_stemmers::{Algorithm, Stemmer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A scoring window spans this many blocks of `OVERLAP` lines, and the next
/// one starts `STRIDE` blocks later: the grid of Stage 2's 100-line windows,
/// 20 shared. Stage 2 cuts it to a file's last line, Stage 1 to its last
/// token, and only Stage 2 splits a window at its byte cap.
const SPAN: usize = WINDOW / OVERLAP;
const STRIDE: usize = SPAN - 1;
const _: () = assert!(WINDOW.is_multiple_of(OVERLAP) && STRIDE > 0);

/// Feedback expansion's measured operating point: a query's 10 best documents
/// nominate 10 terms. Deeper or wider feedback drifts off topic.
const FEEDBACK_DOCS: usize = 10;
const FEEDBACK_TERMS: usize = 10;

/// Distinct tokens whose term a scanning thread remembers. Past it a token is
/// resolved again on every sight: slower, never different.
const MEMO_CAP: usize = 1 << 14;

/// How one lane scores its files. `Config::ranker` builds one per file kind.
#[derive(Clone, Copy, Debug)]
pub struct Ranker {
    /// Term-frequency saturation.
    pub k1: f64,
    /// Length normalization.
    pub b: f64,
    /// Saturation of a term's frequency in the query; 0 counts every term once.
    pub k3: f64,
    /// Weight added to the terms of a variant's title.
    pub title_boost: f64,
    /// Share of a file's best-window score added to its score; 0 skips windows.
    pub window_weight: f64,
    /// Match Snowball stems of ASCII tokens instead of the tokens themselves.
    pub stem: bool,
    /// Weight of the feedback terms in the expanded query; 0 skips expansion.
    pub feedback_weight: f64,
}

/// One scanned file.
struct Doc {
    path: String,
    /// Tokens of content and path.
    len: f64,
    /// Occurrences of each query term in content and path.
    tf: Vec<u32>,
    /// Content tokens per block of `OVERLAP` lines, up to the last token's
    /// block. Empty unless the lane scores windows, like `hits`.
    blocks: Vec<u32>,
    /// (block, query term) of every content occurrence, in file order.
    hits: Vec<(u32, u32)>,
    /// Every content term with its count, by term id as numbered by the
    /// thread `scanner` that read the file. Empty unless the lane expands its
    /// queries, like `path_terms`.
    content: Vec<(u32, u32)>,
    /// Term of every path token.
    path_terms: Vec<u32>,
    scanner: usize,
}

/// One BM25-scored corpus: per-file counts of the query terms, rebuilt per
/// invocation and asked only the variants it was built for.
pub struct Bm25Index {
    ranker: Ranker,
    docs: Vec<Doc>,
    avgdl: f64,
    /// The length a window is normalized by: the lane's content tokens ×
    /// `WINDOW / (WINDOW − OVERLAP)` over its window count. It is the mean
    /// window length where files are long; a one-window file counts 1.25×
    /// its own.
    window_len: f64,
    /// The query terms, sorted: a term's position is its id in every thread.
    query: Vec<String>,
    /// Inverse document frequency of each query term.
    idf: Vec<f64>,
    /// Per variant, the weight of each query term (0 when the variant or the
    /// corpus lacks it).
    weights: Vec<Vec<f64>>,
    /// Per scanning thread, the other terms it met and the ids it gave them.
    /// Threads number on their own, so the scan shares nothing and feedback
    /// compares terms across threads by text.
    numbered: Vec<HashMap<String, u32>>,
}

impl Bm25Index {
    /// Read and index every walked file (repo-relative paths, path tokens
    /// included in the document). Unreadable/non-UTF-8 files are skipped with
    /// a warning, never fatal — they simply drop out of the candidate pool.
    pub fn build_from_files(
        root: &Path,
        walked: &[PathBuf],
        ranker: Ranker,
        variants: &[Variant],
    ) -> Self {
        let paths = walked
            .iter()
            .map(|abs| {
                abs.strip_prefix(root)
                    .unwrap_or(abs)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let read = |i: usize| std::fs::read_to_string(&walked[i]).ok();
        Self::scan(paths, read, ranker, variants, cores(), MEMO_CAP)
    }

    /// Index in-memory (path, content) documents.
    pub fn build(docs: Vec<(String, String)>, ranker: Ranker, variants: &[Variant]) -> Self {
        let (paths, contents): (Vec<_>, Vec<_>) = docs.into_iter().unzip();
        let read = |i: usize| Some(contents[i].clone());
        Self::scan(paths, read, ranker, variants, cores(), MEMO_CAP)
    }

    /// Count the variants' terms in every document; `read` gives the text at
    /// a position of `paths`, or `None` when it cannot be read. Every token
    /// counts toward document length, but only a lane that expands its
    /// queries counts terms the variants lack — elsewhere a full-vocabulary
    /// index would only cost Stage 1 time and memory. Reading + tokenizing
    /// dominates Stage 1, so files are scanned once, on `threads` threads
    /// that each remember up to `memo_cap` tokens; results merge in corpus
    /// order, and neither number changes a ranking.
    fn scan(
        paths: Vec<String>,
        read: impl Fn(usize) -> Option<String> + Sync,
        ranker: Ranker,
        variants: &[Variant],
        threads: usize,
        memo_cap: usize,
    ) -> Self {
        let lexicon = Lexicon::new(&ranker, variants);
        let windowed = ranker.window_weight > 0.0;
        let scanner = |thread| Scanner {
            thread,
            memo_cap,
            memo: HashMap::new(),
            numbered: HashMap::new(),
        };
        let (scanned, scanners) = parallel_map(paths.len(), threads, scanner, |scanner, i| {
            read(i).map(|content| lexicon.count(&paths[i], &content, scanner, windowed))
        });
        let mut docs = Vec::new();
        for (path, doc) in paths.iter().zip(scanned) {
            match doc {
                Some(doc) => docs.push(doc),
                None => eprintln!("jevr: skipping unreadable {path}"),
            }
        }
        let n = docs.len() as f64;
        let avgdl = (docs.iter().map(|d| d.len).sum::<f64>() / n.max(1.0)).max(1.0);
        let (mut tokens, mut windows) = (0u64, 0usize);
        for doc in &docs {
            tokens += doc.blocks.iter().map(|&b| u64::from(b)).sum::<u64>();
            windows += window_count(doc.blocks.len());
        }
        let window_len =
            (tokens as f64 * WINDOW as f64 / (WINDOW - OVERLAP) as f64 / windows.max(1) as f64)
                .max(1.0);
        let df: Vec<f64> = (0..lexicon.query.len())
            .map(|term| docs.iter().filter(|d| d.tf[term] > 0).count() as f64)
            .collect();
        let weights = variants
            .iter()
            .map(|variant| {
                let mut count = vec![0.0f64; df.len()];
                for term in lexicon.terms(&variant.text) {
                    count[lexicon.query[&term] as usize] += 1.0;
                }
                let mut boost = vec![0.0f64; df.len()];
                for term in lexicon.terms(&variant.title) {
                    if let Some(&id) = lexicon.query.get(&term) {
                        boost[id as usize] = ranker.title_boost;
                    }
                }
                (0..df.len())
                    .map(|term| match count[term] {
                        count if count > 0.0 && df[term] > 0.0 => {
                            count * (ranker.k3 + 1.0) / (count + ranker.k3) + boost[term]
                        }
                        _ => 0.0,
                    })
                    .collect()
            })
            .collect();
        let mut query: Vec<(String, u32)> = lexicon.query.into_iter().collect();
        query.sort_unstable_by_key(|&(_, id)| id);
        Self {
            ranker,
            idf: df.into_iter().map(|df| idf(n, df)).collect(),
            docs,
            avgdl,
            window_len,
            query: query.into_iter().map(|(term, _)| term).collect(),
            weights,
            numbered: scanners.into_iter().map(|s| s.numbered).collect(),
        }
    }

    /// Top-`cap` file paths for the `variant`-th variant the index was built
    /// with, best score first, ties in corpus order. OR semantics over query
    /// terms; zero-score docs are never returned.
    pub fn top(&self, variant: usize, cap: usize) -> Vec<String> {
        let weights = &self.weights[variant];
        let mut scores = self.scores(weights);
        if self.ranker.feedback_weight > 0.0 {
            self.expand(weights, &mut scores);
        }
        let ranked = ranking(&scores).into_iter().take(cap);
        ranked.map(|doc| self.docs[doc].path.clone()).collect()
    }

    /// Weighted BM25 of every document, plus `window_weight` × its best window.
    fn scores(&self, weights: &[f64]) -> Vec<f64> {
        let mut seen = vec![0u32; weights.len()];
        self.docs
            .iter()
            .map(|doc| {
                let norm = self.norm(doc.len, self.avgdl);
                let mut score = 0.0;
                for (term, &tf) in doc.tf.iter().enumerate() {
                    if tf > 0 && weights[term] > 0.0 {
                        score += weights[term] * self.idf[term] * self.saturated(tf, norm);
                    }
                }
                if score > 0.0 && self.ranker.window_weight > 0.0 {
                    score += self.ranker.window_weight * self.best_window(doc, weights, &mut seen);
                }
                score
            })
            .collect()
    }

    /// Highest weighted BM25 among the document's windows, each scored as a
    /// document of its own with its length normalized by `window_len`. `seen`
    /// is scratch, all zeros between calls.
    fn best_window(&self, doc: &Doc, weights: &[f64], seen: &mut [u32]) -> f64 {
        let mut best = 0.0f64;
        for window in 0..window_count(doc.blocks.len()) {
            let from = window * STRIDE;
            let to = (from + SPAN).min(doc.blocks.len());
            let len: u32 = doc.blocks[from..to].iter().sum();
            let norm = self.norm(f64::from(len), self.window_len);
            let first = doc.hits.partition_point(|hit| (hit.0 as usize) < from);
            let end = doc.hits.partition_point(|hit| (hit.0 as usize) < to);
            for &(_, term) in &doc.hits[first..end] {
                seen[term as usize] += 1;
            }
            let mut score = 0.0;
            for &(_, term) in &doc.hits[first..end] {
                // A term's first hit takes its count; its later hits find zero.
                let tf = std::mem::take(&mut seen[term as usize]);
                if tf > 0 {
                    let term = term as usize;
                    score += weights[term] * self.idf[term] * self.saturated(tf, norm);
                }
            }
            best = best.max(score);
        }
        best
    }

    /// Rescore with the query expanded by pseudo-relevance feedback: the terms
    /// that best tell the query's `FEEDBACK_DOCS` best documents from the rest
    /// of the corpus join it, sharing `feedback_weight` of the total weight.
    /// It recovers documents that phrase the topic in words the query lacks.
    fn expand(&self, weights: &[f64], scores: &mut [f64]) {
        let feedback: Vec<usize> = ranking(scores).into_iter().take(FEEDBACK_DOCS).collect();
        let total: f64 = feedback.iter().map(|&doc| scores[doc]).sum();
        // P(term | feedback documents), each document weighted by its score.
        let mut model: HashMap<&str, f64> = HashMap::new();
        for doc in feedback {
            let (share, doc) = (scores[doc] / total, &self.docs[doc]);
            // The text of this document's term ids, as its thread numbered them.
            let numbered = &self.numbered[doc.scanner];
            let mut text: Vec<&str> = self.query.iter().map(String::as_str).collect();
            text.resize(text.len() + numbered.len(), "");
            for (term, &id) in numbered {
                text[id as usize] = term;
            }
            let len: u32 = doc.content.iter().map(|&(_, tf)| tf).sum();
            for &(id, tf) in &doc.content {
                *model.entry(text[id as usize]).or_default() +=
                    share / f64::from(len) * f64::from(tf);
            }
        }
        let mut model: Vec<(&str, f64)> = model.into_iter().collect();
        model.sort_unstable_by_key(|&(term, _)| term);
        // Each thread's id of every model term, to count the term corpus-wide.
        let none = u32::MAX;
        let id_in = |scanner: usize, term: &str| {
            let queried = self.query.binary_search_by(|q| q.as_str().cmp(term));
            let numbered = || self.numbered[scanner].get(term).copied();
            queried.map_or_else(|_| numbered().unwrap_or(none), |id| id as u32)
        };
        let slots: Vec<Vec<u32>> = (0..self.numbered.len())
            .map(|scanner| {
                let mut slots = vec![none; self.query.len() + self.numbered[scanner].len()];
                for (slot, &(term, _)) in (0..).zip(&model) {
                    if let Some(at) = slots.get_mut(id_in(scanner, term) as usize) {
                        *at = slot;
                    }
                }
                slots
            })
            .collect();
        let mut df = vec![0u32; model.len()];
        for doc in &self.docs {
            for &(id, _) in &doc.content {
                if let Some(count) = df.get_mut(slots[doc.scanner][id as usize] as usize) {
                    *count += 1;
                }
            }
        }
        let n = self.docs.len() as f64;
        let mut strongest: Vec<(&str, f64)> = (model.iter().zip(&df))
            .map(|(&(term, p), &df)| (term, p * idf(n, f64::from(df))))
            .collect();
        strongest.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
        strongest.truncate(FEEDBACK_TERMS);
        if strongest.is_empty() {
            return;
        }
        let mass: f64 = strongest.iter().map(|term| term.1).sum();
        let original = (1.0 - self.ranker.feedback_weight) / weights.iter().sum::<f64>();
        for score in scores.iter_mut() {
            *score *= original;
        }
        for (term, strength) in strongest {
            // The term's occurrences in content and path, per document.
            let ids: Vec<u32> = (0..self.numbered.len()).map(|s| id_in(s, term)).collect();
            let tf: Vec<u32> = (self.docs.iter())
                .map(|doc| {
                    let id = ids[doc.scanner];
                    let at = doc.content.binary_search_by_key(&id, |c| c.0);
                    let in_path = doc.path_terms.iter().filter(|&&t| t == id).count();
                    at.map_or(0, |i| doc.content[i].1) + in_path as u32
                })
                .collect();
            let df = tf.iter().filter(|&&tf| tf > 0).count() as f64;
            let weight = self.ranker.feedback_weight * strength / mass * idf(n, df);
            for ((score, doc), &tf) in scores.iter_mut().zip(&self.docs).zip(&tf) {
                if tf > 0 {
                    *score += weight * self.saturated(tf, self.norm(doc.len, self.avgdl));
                }
            }
        }
    }

    /// BM25 length normalization of a text `len` tokens long.
    fn norm(&self, len: f64, mean: f64) -> f64 {
        1.0 - self.ranker.b + self.ranker.b * len / mean
    }

    /// BM25 term-frequency saturation.
    fn saturated(&self, tf: u32, norm: f64) -> f64 {
        let tf = f64::from(tf);
        tf * (self.ranker.k1 + 1.0) / (tf + self.ranker.k1 * norm)
    }
}

/// Lucene's BM25 inverse document frequency, positive for every `df`.
fn idf(n: f64, df: f64) -> f64 {
    (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
}

/// Windows of a file whose last token sits in block `blocks − 1`: the first
/// always, then one per `STRIDE` blocks while it starts at least one block of
/// overlap before the end — the tail it would add is inside its predecessor.
fn window_count(blocks: usize) -> usize {
    1 + blocks.saturating_sub(2) / STRIDE
}

/// Document ids by descending score, zero scores dropped, ties in corpus order.
fn ranking(scores: &[f64]) -> Vec<usize> {
    let mut ranked: Vec<usize> = (0..scores.len()).filter(|&d| scores[d] > 0.0).collect();
    ranked.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
    ranked
}

/// What one scanning thread remembers between files.
struct Scanner {
    thread: usize,
    memo_cap: usize,
    /// Term id of tokens already resolved, `None` for those the lane leaves
    /// unnumbered: it spares the stemmer on every repeat of a token, which is
    /// most of any text. Holds `memo_cap` tokens at most.
    memo: HashMap<String, Option<u32>>,
    /// Ids this thread gave to terms the query lacks, from the query's count up.
    numbered: HashMap<String, u32>,
}

/// The terms of one lane: what a token's term is, and which terms have ids.
struct Lexicon {
    stemmer: Option<Stemmer>,
    /// The variants' terms, numbered 0..V in sorted order.
    query: HashMap<String, u32>,
    /// Whether scans number every other term too, for feedback to read.
    expands: bool,
}

impl Lexicon {
    fn new(ranker: &Ranker, variants: &[Variant]) -> Self {
        let mut lexicon = Self {
            stemmer: ranker.stem.then(|| Stemmer::create(Algorithm::English)),
            query: HashMap::new(),
            expands: ranker.feedback_weight > 0.0,
        };
        let mut vocabulary: Vec<String> = (variants.iter())
            .flat_map(|variant| lexicon.terms(&variant.text))
            .collect();
        vocabulary.sort_unstable();
        vocabulary.dedup();
        lexicon.query = vocabulary.into_iter().zip(0..).collect();
        lexicon
    }

    /// A token's term: its Snowball stem when the lane stems and the token is
    /// ASCII, else the token itself.
    fn term(&self, token: &str) -> String {
        match &self.stemmer {
            Some(stemmer) if token.is_ascii() => stemmer.stem(token).into_owned(),
            _ => token.to_owned(),
        }
    }

    /// The terms of a text, in order.
    fn terms(&self, text: &str) -> Vec<String> {
        let mut terms = Vec::new();
        for_each_token(text, |token| terms.push(self.term(token)));
        terms
    }

    /// Id of the token's term, `None` when the lane does not number it.
    fn id(&self, token: &str, scanner: &mut Scanner) -> Option<u32> {
        if self.stemmer.is_none() && !self.expands {
            return self.query.get(token).copied();
        }
        if let Some(&id) = scanner.memo.get(token) {
            return id;
        }
        let term = self.term(token);
        let id = self.query.get(&term).copied().or_else(|| {
            let next = (self.query.len() + scanner.numbered.len()) as u32;
            self.expands
                .then(|| *scanner.numbered.entry(term).or_insert(next))
        });
        if scanner.memo.len() < scanner.memo_cap {
            scanner.memo.insert(token.to_owned(), id);
        }
        id
    }

    /// Tokenize one document (content, then path) and count its terms.
    /// Windows need line numbers, so content is tokenized line by line when
    /// `windowed`: lines break only at separators, so the tokens are the same.
    fn count(&self, path: &str, content: &str, scanner: &mut Scanner, windowed: bool) -> Doc {
        let mut tf = vec![0u32; self.query.len()];
        let (mut len, mut blocks, mut hits) = (0u64, Vec::new(), Vec::new());
        let (mut every, mut path_terms) = (Vec::new(), Vec::new());
        let mut lines = content.lines();
        let mut whole = std::iter::once(content);
        let pieces: &mut dyn Iterator<Item = &str> = if windowed { &mut lines } else { &mut whole };
        for (line, piece) in pieces.enumerate() {
            let block = line / OVERLAP;
            for_each_token(piece, |token| {
                len += 1;
                if windowed {
                    if blocks.len() <= block {
                        blocks.resize(block + 1, 0u32);
                    }
                    blocks[block] += 1;
                }
                let Some(term) = self.id(token, scanner) else {
                    return;
                };
                if let Some(count) = tf.get_mut(term as usize) {
                    *count += 1;
                    if windowed {
                        hits.push((block as u32, term));
                    }
                }
                if self.expands {
                    every.push(term);
                }
            });
        }
        for_each_token(path, |token| {
            len += 1;
            let Some(term) = self.id(token, scanner) else {
                return;
            };
            if let Some(count) = tf.get_mut(term as usize) {
                *count += 1;
            }
            if self.expands {
                path_terms.push(term);
            }
        });
        every.sort_unstable();
        let mut content: Vec<(u32, u32)> = Vec::new();
        for term in every {
            match content.last_mut() {
                Some(last) if last.0 == term => last.1 += 1,
                _ => content.push((term, 1)),
            }
        }
        Doc {
            path: path.to_owned(),
            len: len as f64,
            tf,
            blocks,
            hits,
            content,
            path_terms,
            scanner: scanner.thread,
        }
    }
}

/// The threads a scan uses: one per core.
fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

/// `f(state, 0), …, f(state, n − 1)` computed on `threads` threads, in index
/// order, and the threads' states: each thread calls `f` with a state of its
/// own, made by `state` from the thread's number.
fn parallel_map<S: Send, T: Send>(
    n: usize,
    threads: usize,
    state: impl Fn(usize) -> S + Sync,
    f: impl Fn(&mut S, usize) -> T + Sync,
) -> (Vec<T>, Vec<S>) {
    let next = AtomicUsize::new(0);
    let (mut done, mut states) = (Vec::new(), Vec::new());
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads.min(n))
            .map(|thread| {
                let (state, f, next) = (&state, &f, &next);
                scope.spawn(move || {
                    let (mut state, mut done) = (state(thread), Vec::new());
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= n {
                            return (done, state);
                        }
                        done.push((i, f(&mut state, i)));
                    }
                })
            })
            .collect();
        for worker in workers {
            let (part, state) = worker
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e));
            done.extend(part);
            states.push(state);
        }
    });
    done.sort_unstable_by_key(|&(i, _)| i);
    (done.into_iter().map(|(_, value)| value).collect(), states)
}

/// Code-aware tokenizer: split on non-alphanumerics (Unicode-aware, so accented
/// and non-Latin prose survives instead of fragmenting), then split identifiers
/// on `_` and camelCase boundaries (acronym runs preserved: `HTTPResponse` →
/// `http`, `response`). Emits lowercase subtokens plus the whole lowercase
/// identifier when it splits, so `sendCampaign` matches both `send` and
/// `sendcampaign` queries. Pure numbers and >40-byte blobs are dropped.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for_each_token(text, |token| tokens.push(token.to_owned()));
    tokens
}

/// Allocation-free core of [`tokenize`]: calls `emit` with each token in
/// order. Stage 1 tokenizes every walked file, so per-token `String`s would
/// dominate its cost.
pub fn for_each_token(text: &str, mut emit: impl FnMut(&str)) {
    let mut lower = String::new();
    for word in text.split(|c: char| !c.is_alphanumeric() && c != '_') {
        if word.is_empty() || word.len() > 40 {
            continue;
        }
        let mut runs = 0;
        for part in word.split('_') {
            camel_split(part, |run| {
                emit(lowercase(run, &mut lower));
                runs += 1;
            });
        }
        if runs > 1 && word.chars().any(char::is_alphabetic) {
            emit(lowercase(word, &mut lower));
        }
    }
}

/// Emit the camelCase runs of one `_`-free part: uppercase-acronym runs,
/// Capitalized words, lowercase runs, digit runs. Pure-digit runs are dropped.
/// Indices are byte offsets of chars in `part`.
fn camel_split(part: &str, mut push: impl FnMut(&str)) {
    let mut start = 0;
    let mut prev: Option<(usize, char)> = None;
    for (index, c) in part.char_indices() {
        if let Some((prev_index, p)) = prev {
            let boundary = index > start
                && (
                    // lower/digit → Upper starts a new word
                    (c.is_ascii_uppercase() && !p.is_ascii_uppercase())
                    // acronym run ends before its last Upper + lower ("HTTPServer")
                    || (c.is_ascii_lowercase() && p.is_ascii_uppercase() && prev_index > start)
                    // letter ↔ digit boundary
                    || (c.is_ascii_digit() != p.is_ascii_digit())
                );
            if boundary {
                let end = if c.is_ascii_lowercase() && p.is_ascii_uppercase() {
                    prev_index
                } else {
                    index
                };
                push_run(&part[start..end], &mut push);
                start = end;
            }
        }
        prev = Some((index, c));
    }
    push_run(&part[start..], &mut push);
}

fn push_run(run: &str, push: &mut impl FnMut(&str)) {
    if run.is_empty() || run.bytes().all(|b| b.is_ascii_digit()) {
        return;
    }
    push(run);
}

/// `text.to_lowercase()` into a reused buffer; ASCII text (nearly every
/// token) is lowercased in place, byte-identical to `to_lowercase`.
fn lowercase<'a>(text: &str, buffer: &'a mut String) -> &'a str {
    buffer.clear();
    if text.is_ascii() {
        buffer.push_str(text);
        buffer.make_ascii_lowercase();
    } else {
        buffer.push_str(&text.to_lowercase());
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Plain BM25: every refinement off.
    const PLAIN: Ranker = Ranker {
        k1: 1.2,
        b: 0.75,
        k3: 0.0,
        title_boost: 0.0,
        window_weight: 0.0,
        stem: false,
        feedback_weight: 0.0,
    };

    fn untitled(text: &str) -> Variant {
        Variant {
            text: text.into(),
            title: String::new(),
        }
    }

    fn docs(docs: &[(&str, &str)]) -> Vec<(String, String)> {
        docs.iter().map(|&(p, c)| (p.into(), c.into())).collect()
    }

    #[test]
    fn tokenizer_splits_snake_camel_and_acronyms() {
        assert_eq!(
            tokenize("sendCampaign snake_case HTTPResponse"),
            vec![
                "send",
                "campaign",
                "sendcampaign",
                "snake",
                "case",
                "snake_case",
                "http",
                "response",
                "httpresponse",
            ]
        );
    }

    #[test]
    fn tokenizer_keeps_non_ascii_prose_words_whole() {
        assert_eq!(tokenize("Café in Zürich"), vec!["café", "in", "zürich"]);
    }

    #[test]
    fn tokenizer_drops_numbers_and_oversized_blobs() {
        let blob = "x".repeat(41);
        assert_eq!(
            tokenize(&format!("42 {blob} v2ray")),
            vec!["v", "ray", "v2ray"]
        );
    }

    #[test]
    fn top_ranks_matching_file_first_and_respects_cap() {
        let corpus = docs(&[
            ("kelly.py", "def kelly_criterion(bankroll): pass"),
            ("fees.py", "def taker_fee(): pass"),
            ("misc.py", "unrelated content entirely"),
        ]);
        let variants = [
            untitled("kelly criterion bet size"),
            untitled("zzz-no-such-term"),
        ];
        let index = Bm25Index::build(corpus, PLAIN, &variants);
        assert_eq!(index.top(0, 2), vec!["kelly.py"]);
        assert!(index.top(1, 30).is_empty());
    }

    #[test]
    fn path_tokens_match_even_without_content_hits() {
        let corpus = docs(&[
            ("src/circuit_breaker.py", "x = 1"),
            ("src/other.py", "y = 2"),
        ]);
        let index = Bm25Index::build(corpus, PLAIN, &[untitled("circuit breaker")]);
        assert_eq!(index.top(0, 30), vec!["src/circuit_breaker.py"]);
    }

    #[test]
    fn title_and_repeated_terms_outweigh_the_rest_of_the_query() {
        let corpus = docs(&[("a.py", "retry retry"), ("b.py", "socket socket")]);
        let weighted = Ranker {
            k3: 2.0,
            title_boost: 3.0,
            ..PLAIN
        };
        let titled = Variant {
            text: "socket retry".into(),
            title: "socket".into(),
        };
        let index = Bm25Index::build(corpus.clone(), weighted, &[titled]);
        assert_eq!(index.top(0, 1), vec!["b.py"]);
        let index = Bm25Index::build(corpus, weighted, &[untitled("socket retry retry")]);
        assert_eq!(index.top(0, 1), vec!["a.py"]);
    }

    #[test]
    fn a_dense_window_outranks_the_same_terms_scattered() {
        let filler = "pad\n".repeat(150);
        let dense = format!("{filler}kelly criterion\n{filler}");
        let scattered = format!("kelly\n{filler}{filler}criterion\n");
        let corpus = docs(&[("scattered.py", &scattered), ("dense.py", &dense)]);
        let variants = [untitled("kelly criterion")];
        let plain = Bm25Index::build(corpus.clone(), PLAIN, &variants);
        assert_eq!(plain.top(0, 1), vec!["scattered.py"]);
        let windowed = Ranker {
            window_weight: 0.5,
            ..PLAIN
        };
        let index = Bm25Index::build(corpus, windowed, &variants);
        assert_eq!(index.top(0, 1), vec!["dense.py"]);
    }

    #[test]
    fn stems_match_inflected_prose_and_leave_the_code_lane_exact() {
        let corpus = docs(&[
            ("a.md", "The sockets were reconnecting."),
            ("b.md", "Nothing here."),
        ]);
        let variants = [untitled("reconnect socket")];
        assert!(Bm25Index::build(corpus.clone(), PLAIN, &variants)
            .top(0, 30)
            .is_empty());
        let stemmed = Ranker {
            stem: true,
            ..PLAIN
        };
        let index = Bm25Index::build(corpus, stemmed, &variants);
        assert_eq!(index.top(0, 30), vec!["a.md"]);
    }

    #[test]
    fn feedback_reaches_documents_that_share_no_query_term() {
        let corpus = docs(&[
            ("a.md", "statin therapy lowers cholesterol"),
            ("b.md", "statin doses and cholesterol outcomes"),
            ("c.md", "cholesterol in the diet"),
            ("d.md", "weather report"),
            ("e.md", "football results"),
        ]);
        let variants = [untitled("statin")];
        let plain = Bm25Index::build(corpus.clone(), PLAIN, &variants);
        assert_eq!(plain.top(0, 30), vec!["a.md", "b.md"]);
        let expanding = Ranker {
            feedback_weight: 0.1,
            ..PLAIN
        };
        let index = Bm25Index::build(corpus, expanding, &variants);
        assert_eq!(index.top(0, 30), vec!["a.md", "b.md", "c.md"]);
    }

    /// A file's windows on Stage 2's grid, up to its last line holding a
    /// token, each scored from the text alone: the reference `best_window`
    /// must agree with.
    fn best_window_reference(index: &Bm25Index, content: &str, terms: &[&str]) -> f64 {
        let lines: Vec<Vec<String>> = content.lines().map(tokenize).collect();
        let last = lines.iter().rposition(|l| !l.is_empty()).unwrap_or(0);
        let (mut best, mut start) = (0.0f64, 0);
        loop {
            let window: Vec<&String> = (lines.iter().skip(start).take(WINDOW)).flatten().collect();
            let norm = index.norm(window.len() as f64, index.window_len);
            let mut score = 0.0;
            for (slot, term) in terms.iter().enumerate() {
                let tf = window.iter().filter(|t| t.as_str() == *term).count() as u32;
                if tf > 0 {
                    score += index.weights[0][slot] * index.idf[slot] * index.saturated(tf, norm);
                }
            }
            best = best.max(score);
            if start + WINDOW > last {
                return best;
            }
            start += WINDOW - OVERLAP;
        }
    }

    /// Feedback as the module docs describe it, computed from the texts
    /// alone: the reference `expand` must agree with.
    fn expand_reference(
        index: &Bm25Index,
        corpus: &[(String, String)],
        scores: &[f64],
    ) -> Vec<f64> {
        let lexicon = Lexicon::new(&index.ranker, &[]);
        let content: Vec<Vec<String>> = corpus.iter().map(|d| lexicon.terms(&d.1)).collect();
        let merged: Vec<Vec<String>> = (corpus.iter().zip(&content))
            .map(|(doc, content)| [content.clone(), lexicon.terms(&doc.0)].concat())
            .collect();
        let count = |terms: &[String], term: &str| terms.iter().filter(|t| *t == term).count();
        let feedback: Vec<usize> = ranking(scores).into_iter().take(FEEDBACK_DOCS).collect();
        let total: f64 = feedback.iter().map(|&doc| scores[doc]).sum();
        let mut distinct: Vec<&String> = feedback.iter().flat_map(|&doc| &content[doc]).collect();
        distinct.sort_unstable();
        distinct.dedup();
        let n = corpus.len() as f64;
        let mut strongest: Vec<(&String, f64)> = distinct
            .into_iter()
            .map(|term| {
                let mut p = 0.0;
                for &doc in &feedback {
                    let tf = count(&content[doc], term) as f64;
                    if tf > 0.0 {
                        p += scores[doc] / total / content[doc].len() as f64 * tf;
                    }
                }
                let df = content.iter().filter(|c| c.contains(term)).count() as f64;
                (term, p * idf(n, df))
            })
            .collect();
        strongest.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
        strongest.truncate(FEEDBACK_TERMS);
        let mass: f64 = strongest.iter().map(|term| term.1).sum();
        let kept = 1.0 - index.ranker.feedback_weight;
        let mut expanded: Vec<f64> = scores
            .iter()
            .map(|score| score * (kept / index.weights[0].iter().sum::<f64>()))
            .collect();
        for (term, strength) in strongest {
            let df = merged.iter().filter(|m| m.contains(term)).count() as f64;
            let weight = index.ranker.feedback_weight * strength / mass * idf(n, df);
            for (score, merged) in expanded.iter_mut().zip(&merged) {
                let tf = count(merged, term) as u32;
                if tf > 0 {
                    let norm = index.norm(merged.len() as f64, index.avgdl);
                    *score += weight * index.saturated(tf, norm);
                }
            }
        }
        expanded
    }

    /// Prose of inflected words, so stems merge terms and scanning threads
    /// meet the same terms.
    fn prose() -> impl Strategy<Value = String> {
        let words = vec![
            "run", "runs", "running", "cat", "cats", "dog", "dogs", "walk", "walked", "walking",
            "tree", "trees", "café", "sing", "sings", "singing", "x1", "bird",
        ];
        prop::collection::vec(prop::sample::select(words), 0..40).prop_map(|w| w.join(" "))
    }

    /// Files of a few vocabulary words over many short lines, so windows
    /// overlap, end mid-file and sometimes hold no query term at all.
    fn file() -> impl Strategy<Value = String> {
        let line = prop::collection::vec(prop::sample::select(vec!["a", "b", "c", "x", "y"]), 0..3);
        prop::collection::vec(line, 0..400)
            .prop_map(|lines| lines.iter().map(|l| l.join(" ") + "\n").collect())
    }

    proptest! {
        #[test]
        fn tokenizing_line_by_line_yields_the_whole_text_tokens(
            lines in prop::collection::vec(any::<String>(), 0..5),
        ) {
            let text = lines.join("\n");
            let by_line: Vec<String> = text.lines().flat_map(tokenize).collect();
            prop_assert_eq!(by_line, tokenize(&text));
        }

        #[test]
        fn a_scan_ranks_the_same_on_any_threads_with_any_memo(
            texts in prop::collection::vec(prose(), 0..14),
            threads in 1usize..5,
            memo_cap in prop::sample::select(vec![0, 1, MEMO_CAP]),
            code in any::<bool>(),
        ) {
            let ranker = if code {
                Ranker { window_weight: 0.5, ..PLAIN }
            } else {
                Ranker { stem: true, feedback_weight: 0.1, ..PLAIN }
            };
            let variants = [untitled("run cats"), untitled("singing bird")];
            let ranked = |threads, memo_cap| {
                let paths = (0..texts.len()).map(|i| format!("dogs/{i}.md")).collect();
                let read = |i: usize| Some(texts[i].clone());
                let index = Bm25Index::scan(paths, read, ranker, &variants, threads, memo_cap);
                [index.top(0, usize::MAX), index.top(1, usize::MAX)]
            };
            prop_assert_eq!(ranked(threads, memo_cap), ranked(1, MEMO_CAP));
        }

        #[test]
        fn a_query_term_weighs_more_the_more_the_query_repeats_it_up_to_a_bound(
            repeats in 1usize..40,
            k3 in 0.0f64..10.0,
            title_boost in 0.0f64..5.0,
        ) {
            let ranker = Ranker { k3, title_boost, ..PLAIN };
            let weight = |repeats: usize, title: &str| {
                let text = "kelly ".repeat(repeats) + "absent";
                let variant = Variant { text, title: title.into() };
                let index = Bm25Index::build(docs(&[("a.py", "kelly")]), ranker, &[variant]);
                (index.weights[0][1], index.weights[0][0])
            };
            let (once, absent) = weight(1, "");
            let (often, _) = weight(repeats, "");
            let (oftener, _) = weight(repeats + 1, "");
            prop_assert_eq!(absent, 0.0);
            prop_assert!((once - 1.0).abs() <= 1e-12);
            let slack = 1e-12;
            prop_assert!(once <= often + slack && often <= oftener + slack);
            prop_assert!(oftener <= k3 + 1.0 + slack);
            let (titled, _) = weight(repeats, "kelly absent");
            prop_assert!((titled - often - title_boost).abs() <= 1e-12);
        }

        #[test]
        fn best_window_agrees_with_windows_cut_from_the_text(
            files in prop::collection::vec(file(), 1..4),
        ) {
            let terms = ["a", "b", "c"];
            let corpus: Vec<(String, String)> = (0..).zip(&files)
                .map(|(i, content): (usize, _)| (format!("{i}.zz"), content.clone()))
                .collect();
            let ranker = Ranker { window_weight: 0.5, ..PLAIN };
            let index = Bm25Index::build(corpus, ranker, &[untitled("a b c")]);
            let mut seen = vec![0; terms.len()];
            for (doc, content) in index.docs.iter().zip(&files) {
                let fast = index.best_window(doc, &index.weights[0], &mut seen);
                let reference = best_window_reference(&index, content, &terms);
                prop_assert!((fast - reference).abs() <= 1e-9 * reference.max(1.0));
            }
        }

        #[test]
        fn feedback_agrees_with_expansion_computed_from_the_texts(
            texts in prop::collection::vec(prose(), 1..14),
            stem in any::<bool>(),
        ) {
            let corpus: Vec<(String, String)> = (0..).zip(&texts)
                .map(|(i, text): (usize, _)| (format!("dogs/{i}.md"), text.clone()))
                .collect();
            let ranker = Ranker { stem, feedback_weight: 0.1, ..PLAIN };
            let index = Bm25Index::build(corpus.clone(), ranker, &[untitled("run cats")]);
            let plain = index.scores(&index.weights[0]);
            let mut fast = plain.clone();
            index.expand(&index.weights[0], &mut fast);
            let reference = if plain.iter().any(|&s| s > 0.0) {
                expand_reference(&index, &corpus, &plain)
            } else {
                plain
            };
            for (fast, reference) in fast.iter().zip(&reference) {
                let close = (fast - reference).abs() <= 1e-9 * reference.max(1.0);
                prop_assert!(close, "{fast} != {reference}");
            }
        }

        #[test]
        fn top_is_capped_distinct_and_holds_only_matching_files(
            files in prop::collection::vec(file(), 0..6),
            cap in 0usize..8,
            window_weight in prop::sample::select(vec![0.0, 0.5]),
            stem in any::<bool>(),
            feedback_weight in prop::sample::select(vec![0.0, 0.1]),
        ) {
            let corpus: Vec<(String, String)> = (0..).zip(&files)
                .map(|(i, content): (usize, _)| (format!("{i}.zz"), content.clone()))
                .collect();
            let weighted = Ranker { k3: 2.0, title_boost: 3.0, ..PLAIN };
            let ranker = Ranker { window_weight, stem, feedback_weight, ..weighted };
            let variant = Variant { text: "a b b".into(), title: "a".into() };
            let top = Bm25Index::build(corpus, ranker, &[variant]).top(0, cap);
            prop_assert!(top.len() <= cap);
            let mut distinct = top.clone();
            distinct.sort();
            distinct.dedup();
            prop_assert_eq!(distinct.len(), top.len());
            // Feedback may add a file that matches only its terms, which are
            // content terms of files matching the query.
            let queried = |token: &String| token == "a" || token == "b";
            let matching = |content: &&String| tokenize(content).iter().any(queried);
            let fed: Vec<String> = (files.iter().filter(matching))
                .flat_map(|content| tokenize(content))
                .collect();
            for path in &top {
                let file = &files[path.trim_end_matches(".zz").parse::<usize>().unwrap()];
                let expanded = tokenize(file).iter().any(|token| fed.contains(token));
                prop_assert!(matching(&file) || feedback_weight > 0.0 && expanded);
            }
        }
    }
}
