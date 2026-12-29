//! Lightweight, dependency-free fuzzy matching for game titles and search fallback.

/// Restricted Damerau-Levenshtein (optimal string alignment) distance over
/// Unicode scalar values.
pub fn damerau_levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    damerau_levenshtein_chars(&a, &b)
}

fn damerau_levenshtein_chars(a: &[char], b: &[char]) -> usize {
    let m = a.len();
    let n = b.len();
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }

    let mut prev_prev = vec![0usize; n + 1];
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0usize; n + 1];

    for i in 1..=m {
        curr[0] = i;
        let ai = a[i - 1];
        for j in 1..=n {
            let bj = b[j - 1];
            let cost = usize::from(ai != bj);
            let mut best = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && ai == b[j - 2] && a[i - 2] == bj {
                best = best.min(prev_prev[j - 2] + 1);
            }
            curr[j] = best;
        }
        std::mem::swap(&mut prev_prev, &mut prev);
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[n]
}

fn lowercase_chars(s: &str) -> Vec<char> {
    s.trim().chars().flat_map(char::to_lowercase).collect()
}

/// Split lowercased text into alphanumeric word slices.
fn word_ranges(chars: &[char]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = None;
    for (i, ch) in chars.iter().enumerate() {
        if ch.is_alphanumeric() {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(s) = start.take() {
            ranges.push((s, i));
        }
    }
    if let Some(s) = start {
        ranges.push((s, chars.len()));
    }
    ranges
}

/// Distance between `query` and `candidate` (case-insensitive, Unicode-safe).
///
/// Considers both the full strings and contiguous word spans in `candidate`
/// matching the query's word count, so `"Cyberpnk"` scores 1 against
/// `"Cyberpunk 2077"` and `"Battlefild"` scores 1 against `"Battlefield™ V"`.
pub fn fuzzy_distance(query: &str, candidate: &str) -> usize {
    let q = lowercase_chars(query);
    if q.is_empty() {
        return 0;
    }
    let c = lowercase_chars(candidate);
    if c.is_empty() {
        return q.len();
    }
    let (best, _) = distance_pair(&q, &c);
    best
}

fn distance_pair(q: &[char], c: &[char]) -> (usize, usize) {
    let full = damerau_levenshtein_chars(q, c);
    let mut best = full;
    if best == 0 {
        return (0, 0);
    }

    let q_words = word_ranges(q);
    let c_words = word_ranges(c);
    if q_words.len() == 1 {
        let (qs, qe) = q_words[0];
        let qw = &q[qs..qe];
        for (cs, ce) in c_words {
            let cw = &c[cs..ce];
            if cw.len().abs_diff(qw.len()) >= best {
                continue;
            }
            let d = damerau_levenshtein_chars(qw, cw);
            if d < best {
                best = d;
                if best == 0 {
                    break;
                }
            }
        }
    } else if !q_words.is_empty() && c_words.len() >= q_words.len() {
        let (qs, qe) = (q_words[0].0, q_words[q_words.len() - 1].1);
        let q_span = &q[qs..qe];
        let w = q_words.len();
        for pair in c_words.windows(w) {
            let span = &c[pair[0].0..pair[w - 1].1];
            if span.len().abs_diff(q_span.len()) >= best {
                continue;
            }
            let d = damerau_levenshtein_chars(q_span, span);
            if d < best {
                best = d;
                if best == 0 {
                    break;
                }
            }
        }
    }

    (best, full)
}

/// Maximum edit distance allowed for a fuzzy library match.
pub fn max_distance(query_len: usize) -> usize {
    match query_len {
        0..=3 => 0,
        4..=5 => 1,
        6..=9 => 2,
        _ => 3,
    }
}

/// Pre-normalized query for matching against many candidates.
pub struct FuzzyQuery {
    lower: String,
    chars: Vec<char>,
    limit: usize,
}

impl FuzzyQuery {
    /// Returns `None` when `query` is empty or whitespace-only.
    pub fn new(query: &str) -> Option<Self> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return None;
        }
        let lower = trimmed.to_lowercase();
        let chars: Vec<char> = lower.chars().collect();
        let limit = max_distance(chars.len());
        Some(Self { lower, chars, limit })
    }

    pub fn matches(&self, candidate: &str) -> bool {
        if model::contains_ignore_case(candidate, &self.lower) {
            return true;
        }
        if self.limit == 0 {
            return false;
        }
        let c = lowercase_chars(candidate);
        if c.is_empty() {
            return false;
        }
        distance_pair(&self.chars, &c).0 <= self.limit
    }
}

/// Whether `candidate` matches `query` either as a case-insensitive substring
/// or within the typo tolerance threshold.
pub fn fuzzy_matches(query: &str, candidate: &str) -> bool {
    let Some(q) = FuzzyQuery::new(query) else {
        return true;
    };
    q.matches(candidate)
}

/// Sort `items` in place by fuzzy proximity to `query` (closest match first).
pub fn sort_by_distance<T>(query: &str, items: &mut [T], name: impl Fn(&T) -> &str) {
    let q = lowercase_chars(query);
    if q.is_empty() {
        return;
    }
    items.sort_by_cached_key(|item| {
        let c = lowercase_chars(name(item));
        let (best, full) = distance_pair(&q, &c);
        (best, full, c.len())
    });
}

/// Shortened prefix for a fallback store search when the exact query yields no
/// results. Returns `None` for terms shorter than 5 characters.
///
/// Drops the last 3 characters for terms of 8+ characters (e.g. `"Battlefild"`
/// -> `"Battlef"`), or the last 2 characters for 5–7 characters.
pub fn fallback_prefix(term: &str) -> Option<String> {
    let trimmed = term.trim();
    let len = trimmed.chars().count();
    if len < 5 {
        return None;
    }
    let drop = if len >= 8 { 3 } else { 2 };
    let keep = len.saturating_sub(drop);
    let prefix: String = trimmed.chars().take(keep).collect();
    let prefix = prefix.trim_end().to_string();
    if prefix.chars().count() < 3 || prefix == trimmed {
        return None;
    }
    Some(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_common_game_typos() {
        assert_eq!(fuzzy_distance("Battlefild", "Battlefield"), 1);
        assert_eq!(fuzzy_distance("Battlefild", "Battlefield™ V"), 1);
        assert_eq!(fuzzy_distance("Cyberpnk", "Cyberpunk"), 1);
        assert_eq!(fuzzy_distance("Cyberpnk", "Cyberpunk 2077"), 1);
        assert_eq!(fuzzy_distance("Batltefield", "Battlefield"), 1);
        assert_eq!(fuzzy_distance("Eldne Ring", "Elden Ring"), 1);
        assert_eq!(fuzzy_distance("Elden Rng", "Elden Ring: Shadow of the Erdtree"), 1);
        assert!(fuzzy_matches("Battlefild", "Battlefield"));
        assert!(fuzzy_matches("Cyberpnk", "Cyberpunk 2077"));
        assert!(!fuzzy_matches("cs", "Hades"));
        assert!(!fuzzy_matches("asdfg", "Hades"));
    }

    #[test]
    fn handles_empty_and_unicode_without_panicking() {
        assert_eq!(damerau_levenshtein("", ""), 0);
        assert_eq!(damerau_levenshtein("", "Portal"), 6);
        assert_eq!(damerau_levenshtein("Portal", ""), 6);
        assert_eq!(fuzzy_distance("", "Portal"), 0);
        assert_eq!(fuzzy_distance("Portal", ""), 6);
        assert!(fuzzy_matches("", "Anything"));
        assert!(!fuzzy_matches("Portal", ""));
        assert_eq!(fuzzy_distance("café", "cafe"), 1);
        assert_eq!(fuzzy_distance("Ведмак", "Ведьмак 3"), 1);
        assert!(fuzzy_matches("Ведмак", "Ведьмак 3"));
        assert_eq!(damerau_levenshtein("日本語", "日本"), 1);
    }

    #[test]
    fn builds_fallback_prefix_for_store_search() {
        assert_eq!(fallback_prefix("Battlefild").as_deref(), Some("Battlef"));
        assert_eq!(fallback_prefix("Cyberpnk").as_deref(), Some("Cyber"));
        assert_eq!(fallback_prefix("Portl").as_deref(), Some("Por"));
        assert_eq!(fallback_prefix("Elden Rng").as_deref(), Some("Elden"));
        assert_eq!(fallback_prefix("abcd"), None);
        assert_eq!(fallback_prefix("  "), None);
        assert_eq!(fallback_prefix("Ведьмак").as_deref(), Some("Ведьм"));
        assert_eq!(fallback_prefix("日本語テスト").as_deref(), Some("日本語テ"));
    }

    #[test]
    fn sorts_results_by_closest_fuzzy_match() {
        let mut names = vec!["Battlefleet Gothic", "Battlefield 2042", "Battlefield"];
        sort_by_distance("Battlefild", &mut names, |s| s);
        assert_eq!(names, vec!["Battlefield", "Battlefield 2042", "Battlefleet Gothic"]);
    }

    #[test]
    fn fuzzy_query_reuses_normalized_query() {
        assert!(FuzzyQuery::new("   ").is_none());
        let q = FuzzyQuery::new("  Cyberpnk  ").unwrap();
        assert!(q.matches("Cyberpunk 2077"));
        assert!(!q.matches("Hades"));
    }
}
