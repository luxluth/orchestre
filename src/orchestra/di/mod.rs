//! Small fuzzy full-text index for short strings (titles, names).
//!
//! Ranking is TF-IDF cosine over sparse vectors, with typo tolerance on the
//! query side:
//!
//! 1. Keys and queries are normalized the same way: lowercased, accents
//!    stripped ("Quête" → "quete"), ligatures expanded ("œ" → "oe"), split on
//!    anything that is not alphanumeric.
//! 2. Each query token is expanded to the vocabulary tokens it fuzzy-matches.
//!    An exact match weighs 1; a fuzzy one weighs less, by match quality and by
//!    how different the lengths are, so "la" prefers "la" over "labrinth".
//! 3. Tokens are weighted by rarity (BM25 IDF), so "the" or "la" count less
//!    than "quete".
//! 4. A key scores, for each query token, through its best expansion only:
//!    "La La Land" does not get credit twice for "la".
//!
//! Keys whose normalized text is identical share one entry, so a song and its
//! single-track album named the same come back together.

use std::collections::HashMap;

use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// How many vocabulary tokens one query token may expand to.
const MAX_EXPANSIONS: usize = 10;
/// Upper bound for a fuzzy (non exact) token match weight.
const MAX_FUZZY_WEIGHT: f32 = 0.9;
/// Share of a token's score that comes from match quality alone; the rest
/// comes from the entry's TF-IDF weight for that token.
const MATCH_SHARE: f32 = 0.5;

type TokenId = u32;

/// Lowercases, strips accents and expands ligatures.
fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.nfkd() {
        if is_combining_mark(c) {
            continue;
        }
        match c {
            'œ' | 'Œ' => out.push_str("oe"),
            'æ' | 'Æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            'ø' | 'Ø' => out.push('o'),
            'đ' | 'Đ' => out.push('d'),
            'ł' | 'Ł' => out.push('l'),
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

fn tokenize(s: &str) -> Vec<String> {
    normalize(s)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// Vocabulary: token text ↔ id, plus how many entries contain each token.
#[derive(Debug, Default, Clone)]
pub struct Grammar {
    pub tokens: Vec<String>,
    pub index: HashMap<String, TokenId>,
    /// Number of entries containing the token (document frequency).
    pub doc_freq: Vec<u32>,
}

impl Grammar {
    fn intern(&mut self, token: String) -> TokenId {
        if let Some(&id) = self.index.get(&token) {
            return id;
        }
        let id = self.tokens.len() as TokenId;
        self.tokens.push(token.clone());
        self.index.insert(token, id);
        self.doc_freq.push(0);
        id
    }
}

/// One searchable text with every value inserted under it.
#[derive(Debug, Clone)]
struct Entry<V> {
    /// L2-normalized TF-IDF weights, sorted by token id.
    vector: Vec<(TokenId, f32)>,
    values: Vec<V>,
}

impl<V> Entry<V> {
    fn weight(&self, token: TokenId) -> f32 {
        self.vector
            .binary_search_by_key(&token, |&(t, _)| t)
            .map_or(0.0, |i| self.vector[i].1)
    }
}

#[derive(Debug, Clone)]
pub struct Di<V> {
    inserted: Vec<(String, V)>,
    entries: Vec<Entry<V>>,
    /// Token → entries containing it.
    postings: HashMap<TokenId, Vec<usize>>,
    /// Inverse document frequency, by token id.
    idf: Vec<f32>,
    pub grammar: Grammar,
}

impl<V> Default for Di<V> {
    fn default() -> Self {
        Self {
            inserted: Vec::new(),
            entries: Vec::new(),
            postings: HashMap::new(),
            idf: Vec::new(),
            grammar: Grammar::default(),
        }
    }
}

impl<V: Copy> Di<V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `value` under `key`. Not searchable until [`Di::finalize`].
    pub fn insert<K: ToString>(&mut self, key: K, value: V) {
        self.inserted.push((key.to_string(), value));
    }

    /// (Re)builds the index from everything inserted so far.
    pub fn finalize(&mut self) {
        self.grammar = Grammar::default();
        self.entries.clear();
        self.postings.clear();

        // Group values by normalized text; keep each entry's term counts.
        let mut by_tokens: HashMap<Vec<(TokenId, u32)>, usize> = HashMap::new();
        let mut counts: Vec<Vec<(TokenId, u32)>> = Vec::new();

        for (key, value) in &self.inserted {
            let mut ids: Vec<TokenId> = tokenize(key)
                .into_iter()
                .map(|t| self.grammar.intern(t))
                .collect();
            if ids.is_empty() {
                continue;
            }
            ids.sort_unstable();

            let mut tf: Vec<(TokenId, u32)> = Vec::new();
            for id in ids {
                match tf.last_mut() {
                    Some((last, n)) if *last == id => *n += 1,
                    _ => tf.push((id, 1)),
                }
            }

            if let Some(&i) = by_tokens.get(&tf) {
                self.entries[i].values.push(*value);
            } else {
                by_tokens.insert(tf.clone(), self.entries.len());
                counts.push(tf);
                self.entries.push(Entry {
                    vector: Vec::new(),
                    values: vec![*value],
                });
            }
        }

        for tf in &counts {
            for &(t, _) in tf {
                self.grammar.doc_freq[t as usize] += 1;
            }
        }
        let n = self.entries.len() as f32;
        self.idf = self
            .grammar
            .doc_freq
            .iter()
            .map(|&df| {
                let df = df as f32;
                (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
            })
            .collect();

        for (i, (entry, tf)) in self.entries.iter_mut().zip(&counts).enumerate() {
            let mut vector: Vec<(TokenId, f32)> = tf
                .iter()
                .map(|&(t, n)| (t, n as f32 * self.idf[t as usize]))
                .collect();
            let norm = vector.iter().map(|(_, w)| w * w).sum::<f32>().sqrt();
            if norm > 0.0 {
                vector.iter_mut().for_each(|(_, w)| *w /= norm);
            }
            for &(t, _) in &vector {
                self.postings.entry(t).or_default().push(i);
            }
            entry.vector = vector;
        }
    }

    /// Vocabulary tokens a query token stands for, with a weight in (0, 1].
    fn expand(&self, matcher: &SkimMatcherV2, query_token: &str) -> Vec<(TokenId, f32)> {
        let Some(perfect) = matcher.fuzzy_match(query_token, query_token) else {
            return Vec::new();
        };
        let query_len = query_token.chars().count() as f32;

        let mut out: Vec<(TokenId, f32)> = self
            .grammar
            .tokens
            .iter()
            .enumerate()
            .filter_map(|(id, token)| {
                if token == query_token {
                    return Some((id as TokenId, 1.0));
                }
                let score = matcher.fuzzy_match(token, query_token)?;
                if score <= 0 {
                    return None;
                }
                let quality = (score as f32 / perfect as f32).min(MAX_FUZZY_WEIGHT);
                let token_len = token.chars().count() as f32;
                let length_ratio = query_len.min(token_len) / query_len.max(token_len);
                Some((id as TokenId, quality * length_ratio.sqrt()))
            })
            .collect();

        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.truncate(MAX_EXPANSIONS);
        out
    }

    /// Best entries for `query`, highest score first. Scores are in [0, 1].
    ///
    /// Each query token contributes through its best expansion present in the
    /// entry: match quality first (exact > prefix > fuzzy), the entry's
    /// TF-IDF weight for that token second. Query tokens themselves are
    /// weighted by the rarity of what was typed, so in "la quete" the "quete"
    /// part matters more than "la".
    pub fn search<K: ToString>(&self, query: K, max: usize) -> Vec<(&Vec<V>, f64)> {
        let matcher = SkimMatcherV2::default();
        let expansions: Vec<Vec<(TokenId, f32)>> = tokenize(&query.to_string())
            .iter()
            .map(|t| self.expand(&matcher, t))
            .filter(|e| !e.is_empty())
            .collect();

        // Rarity of each query token: that of its best expansion (the exact
        // token when it exists, since exact matches sort first).
        let token_weights: Vec<f32> = expansions
            .iter()
            .map(|exp| self.idf[exp[0].0 as usize])
            .collect();
        let total_weight: f32 = token_weights.iter().sum();
        if total_weight <= 0.0 {
            return Vec::new();
        }

        let mut candidates: Vec<usize> = expansions
            .iter()
            .flatten()
            .filter_map(|(t, _)| self.postings.get(t))
            .flatten()
            .copied()
            .collect();
        candidates.sort_unstable();
        candidates.dedup();

        let mut out: Vec<(&Vec<V>, f64)> = candidates
            .into_iter()
            .map(|i| {
                let entry = &self.entries[i];
                let score: f32 = expansions
                    .iter()
                    .zip(&token_weights)
                    .map(|(exp, &token_weight)| {
                        let best = exp
                            .iter()
                            .map(|&(t, quality)| match entry.weight(t) {
                                0.0 => 0.0,
                                w => quality * (MATCH_SHARE + (1.0 - MATCH_SHARE) * w),
                            })
                            .fold(0.0f32, f32::max);
                        token_weight * best
                    })
                    .sum();
                (&entry.values, (score / total_weight) as f64)
            })
            .collect();

        out.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.truncate(max);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(keys: &[&'static str]) -> Di<&'static str> {
        let mut di = Di::new();
        for k in keys {
            di.insert(k, *k);
        }
        di.finalize();
        di
    }

    fn top(di: &Di<&'static str>, query: &str) -> Vec<&'static str> {
        di.search(query, 10)
            .into_iter()
            .flat_map(|(v, _)| v.iter().copied())
            .collect()
    }

    #[test]
    fn normalization() {
        assert_eq!(tokenize("La Quête, Œuvre"), ["la", "quete", "oeuvre"]);
        assert_eq!(tokenize("Beyoncé — Déjà Vu"), ["beyonce", "deja", "vu"]);
    }

    #[test]
    fn prefix_and_exact_both_found() {
        let di = index(&["Le temps", "Lemon tree", "La mer"]);
        let r = top(&di, "le");
        assert_eq!(r[0], "Le temps", "exact token beats prefix: {r:?}");
        assert!(r.contains(&"Lemon tree"));
    }

    #[test]
    fn accents_are_ignored() {
        let di = index(&["La Quête", "Labrinth", "La La Land"]);
        assert_eq!(top(&di, "quete")[0], "La Quête");
        assert_eq!(top(&di, "quête")[0], "La Quête");
    }

    #[test]
    fn exact_word_beats_fuzzy_expansions() {
        let di = index(&[
            "La Quête",
            "Labrinth",
            "La La Land (Original Motion Picture Soundtrack)",
            "Kendrick Lamar",
            "la lune attire la mer",
        ]);
        assert_eq!(top(&di, "la quete")[0], "La Quête");
    }

    #[test]
    fn all_query_words_matter() {
        let di = index(&["GIRLS", "Girls in the Hood", "A Boogie Wit da Hoodie"]);
        assert_eq!(top(&di, "girls hood")[0], "Girls in the Hood");
    }

    #[test]
    fn rare_words_weigh_more() {
        let di = index(&[
            "The Temptations",
            "The Mamas & The Papas",
            "The Weeknd",
            "Theodora",
            "Them Changes",
        ]);
        assert_eq!(top(&di, "the weeknd")[0], "The Weeknd");
    }

    #[test]
    fn exact_common_word_beats_fuzzy_rare_word() {
        let di = index(&[
            "MY, Lover",
            "LOVE YOU",
            "Love Lies",
            "Certified Lover Boy",
            "Lovesick",
        ]);
        let r = top(&di, "love");
        assert!(r[0] == "LOVE YOU" || r[0] == "Love Lies", "{r:?}");

        let di = index(&[
            "Theodora",
            "Them Changes",
            "The Temptations",
            "The Weeknd",
            "These Arms",
        ]);
        assert!(top(&di, "the")[0].starts_with("The "));
    }

    #[test]
    fn prefix_completion() {
        let di = index(&["Stronger", "Stereopony", "Best of Stereopony"]);
        assert_eq!(top(&di, "stron")[0], "Stronger");
    }

    #[test]
    fn typos_are_tolerated() {
        let di = index(&["Stronger", "Strange Days", "Champion"]);
        assert_eq!(top(&di, "strnger")[0], "Stronger");
    }

    #[test]
    fn same_text_shares_an_entry() {
        let mut di = Di::new();
        di.insert("GIRLS", "song");
        di.insert("Girls", "album");
        di.finalize();
        let r = di.search("girls", 10);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, &vec!["song", "album"]);
    }
}
