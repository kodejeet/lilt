//! Normalize names once, then retain just the best visible rows.
use crate::{catalog::App, history::Scores};
use unicode_normalization::UnicodeNormalization;

pub const MAX_RESULTS: usize = 8;
pub const MAX_QUERY: usize = 96;
const EDIT_LEN: usize = 32;

struct Key {
    text: Box<[char]>,
    starts: Box<[usize]>,
    mask: u64,
    short: u64,
}

struct Entry {
    key: Key,
    app: App,
    /// Frecency separates equal search ranks; entries are kept ordered by
    /// descending score so the search loop only compares the existing rank.
    score: u32,
}

pub struct Index {
    entries: Vec<Entry>,
}

pub type Hits = [Option<usize>; MAX_RESULTS];

impl Index {
    pub fn new(mut apps: Vec<App>) -> Self {
        apps.sort_by(|a, b| a.id.cmp(&b.id));
        apps.dedup_by(|a, b| a.id == b.id);
        let mut entries: Vec<_> = apps
            .into_iter()
            .map(|app| Entry {
                key: Key::new(&app.name),
                app,
                score: 0,
            })
            .collect();
        // Sort only on snapshot changes. An ordered index doubles as the
        // stable tie-breaker and as the empty-query result list.
        entries.sort_unstable_by(|a, b| {
            a.key
                .text
                .cmp(&b.key.text)
                .then_with(|| a.app.id.cmp(&b.app.id))
        });
        Self { entries }
    }

    /// Apply launch frecency computed from persisted history. Reordering once
    /// per history change keeps every keystroke on the same rank-only scan.
    pub fn apply_frecency(&mut self, scores: &Scores) {
        if self.entries.is_empty() {
            return;
        }
        for entry in &mut self.entries {
            entry.score = scores.get(&*entry.app.id).copied().unwrap_or(0);
        }
        self.entries.sort_unstable_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.key.text.cmp(&b.key.text))
                .then_with(|| a.app.id.cmp(&b.app.id))
        });
    }

    pub fn app(&self, index: usize) -> &App {
        &self.entries[index].app
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn top(&self, input: &str, count: usize) -> Hits {
        let mut hits = [None; MAX_RESULTS];
        let limit = count.min(MAX_RESULTS).min(self.entries.len());
        if limit == 0 {
            return hits;
        }
        if input.trim().is_empty() {
            for (i, slot) in hits[..limit].iter_mut().enumerate() {
                *slot = Some(i);
            }
            return hits;
        }

        let mut buffer = ['\0'; MAX_QUERY];
        let mut len = 0;
        let mut mask = 0;
        normalized(input, |c, _| {
            if let Some(slot) = buffer.get_mut(len) {
                *slot = c;
                mask |= bit(c);
            }
            len += 1;
        });
        // Never silently search for a truncated prefix.
        if len == 0 || len > buffer.len() {
            return hits;
        }

        let query = &buffer[..len];
        // Short searches cannot contain edits or non-contiguous subsequences.
        // A collision in this filter merely sends another name to the scorer.
        let required = match query {
            [c] => bit(*c),
            [a, b] => pair_bit(*a, *b),
            _ => 0,
        };
        let mut ranks = [Rank::WORST; MAX_RESULTS];
        for (i, entry) in self.entries.iter().enumerate() {
            if required & !entry.key.short != 0 {
                continue;
            }
            let Some(rank) = entry.key.rank(query, mask, ranks[limit - 1]) else {
                continue;
            };
            if rank >= ranks[limit - 1] {
                continue;
            }
            let at = ranks[..limit].partition_point(|old| *old <= rank);
            ranks.copy_within(at..limit - 1, at + 1);
            hits.copy_within(at..limit - 1, at + 1);
            ranks[at] = rank;
            hits[at] = Some(i);
        }
        hits
    }
}

fn bit(c: char) -> u64 {
    1 << (c as u32 & 63)
}

fn pair_bit(a: char, b: char) -> u64 {
    1 << (((a as u32 * 31) ^ b as u32) & 63)
}

/// Emit case-folded scalars and word starts. Keep symbols such as C++ and C#.
/// The common ASCII path needs no normalization buffers.
fn normalized(input: &str, mut emit: impl FnMut(char, bool)) {
    let folded;
    let text = if input.is_ascii() {
        input
    } else {
        folded = fold(input);
        folded.as_str()
    };
    let mut start = true;
    for c in text.chars() {
        if c.is_whitespace()
            || matches!(
                c,
                '-' | '_' | '.' | '/' | ':' | '(' | ')' | '[' | ']' | '–' | '—'
            )
        {
            start = true;
        } else {
            emit(c.to_ascii_lowercase(), start);
            start = false;
        }
    }
}

/// Compatibility-normalize, case-fold, then recompose. This replaces GLib's
/// normalization/casefold dependency while keeping the matcher headless.
fn fold(input: &str) -> String {
    let normalized: String = input.nfkc().collect();
    let mut folded = String::with_capacity(normalized.len());
    for c in normalized.chars() {
        match c {
            'ß' | 'ẞ' => folded.push_str("ss"),
            'ς' => folded.push('σ'),
            _ => folded.extend(c.to_lowercase()),
        }
    }
    folded.nfkc().collect()
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Kind {
    Exact,
    Word,
    Prefix,
    Initials,
    WordPrefix,
    Contains,
    Typo,
    Subsequence,
    Miss,
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct Rank(Kind, usize, usize, usize);

impl Rank {
    const WORST: Self = Self(Kind::Miss, 0, 0, 0);
}

impl Key {
    fn new(input: &str) -> Self {
        let mut text = Vec::with_capacity(input.len());
        let mut starts = Vec::new();
        let mut mask = 0;
        normalized(input, |c, start| {
            if start {
                starts.push(text.len());
            }
            text.push(c);
            mask |= bit(c);
        });
        // Include all adjacent pairs (also across separators) and the
        // first two initials. One-character matches must start a word.
        let mut short = starts.iter().fold(0, |bits, &i| bits | bit(text[i]));
        for pair in text.windows(2) {
            short |= pair_bit(pair[0], pair[1]);
        }
        if let [first, second, ..] = starts.as_slice() {
            short |= pair_bit(text[*first], text[*second]);
        }
        Self {
            short,
            text: text.into(),
            starts: starts.into(),
            mask,
        }
    }

    fn words(&self) -> impl Iterator<Item = (usize, &[char])> {
        self.starts.iter().enumerate().map(move |(i, &start)| {
            let end = self.starts.get(i + 1).copied().unwrap_or(self.text.len());
            (start, &self.text[start..end])
        })
    }

    fn rank(&self, query: &[char], mask: u64, worst: Rank) -> Option<Rank> {
        let cutoff = worst.0;
        let n = self.text.len();
        let m = query.len();
        // A typo costs at least one edit. Once the visible list is full,
        // cap the work at the best cost that can still enter it. Ties lose
        // to earlier names because the index is already in stable order.
        let budget = match m {
            _ if Rank(Kind::Typo, 1, 0, n) >= worst => 0,
            4..=7 => 1,
            8..=EDIT_LEN if cutoff == Kind::Typo => worst.1.min(2),
            8..=EDIT_LEN => 2,
            _ => 0,
        };
        // A collision can only admit extra work, never reject a real match.
        let missing = mask & !self.mask;
        if m > n + budget
            || (missing != 0 && (budget == 0 || missing.count_ones() as usize > budget))
        {
            return None;
        }
        if missing == 0 {
            if self.text.as_ref() == query {
                return Some(Rank(Kind::Exact, 0, 0, n));
            }
            if cutoff == Kind::Exact {
                return None;
            }
            let mut word_prefix = None;
            for (start, word) in self.words() {
                if word.len() == m {
                    if word == query {
                        return Some(Rank(Kind::Word, 0, start, n));
                    }
                } else if cutoff >= Kind::WordPrefix
                    && word_prefix.is_none()
                    && word.starts_with(query)
                {
                    word_prefix = Some(start);
                }
            }
            if cutoff == Kind::Word {
                return None;
            }
            if self.text.starts_with(query) {
                return Some(Rank(Kind::Prefix, 0, 0, n));
            }
            if cutoff == Kind::Prefix {
                return None;
            }
            if m >= 2
                && m <= self.starts.len()
                && self
                    .starts
                    .iter()
                    .zip(query)
                    .all(|(&i, &c)| self.text[i] == c)
            {
                return Some(Rank(Kind::Initials, self.starts.len() - m, 0, n));
            }
            if let Some(start) = word_prefix {
                return Some(Rank(Kind::WordPrefix, 0, start, n));
            }
            if m >= 2
                && cutoff >= Kind::Contains
                && let Some(start) = self.text.windows(m).position(|span| span == query)
            {
                return Some(Rank(Kind::Contains, 0, start, n));
            }
        }

        let mut best = Rank::WORST;
        if budget > 0 {
            let whole = (self.starts.len() > 1).then_some((0, self.text.as_ref()));
            for (start, word) in self.words().chain(whole) {
                if let Some(cost) = distance(query, word, budget) {
                    best = best.min(Rank(Kind::Typo, cost, start, n));
                }
            }
        }
        // Require a word start and a compact span, not isolated letters
        // scattered through a long name. Initialisms were handled above.
        if cutoff >= Kind::Subsequence && best == Rank::WORST && missing == 0 && m >= 3 {
            for &start in &self.starts {
                if self.text[start] != query[0] {
                    continue;
                }
                let mut matched = 0;
                for (i, &c) in self.text[start..].iter().take(2 * m).enumerate() {
                    if c == query[matched] {
                        matched += 1;
                        if matched == m {
                            best = best.min(Rank(Kind::Subsequence, i + 1 - m, start, n));
                            break;
                        }
                    }
                }
            }
        }
        (best != Rank::WORST).then_some(best)
    }
}

/// Banded Damerau–Levenshtein for budgets of one or two. In addition to
/// adjacent swaps, a two-edit transposition can insert or remove one scalar
/// between the swapped endpoints (CA -> ABC). Longer crossings cost > 2.
/// Four rolling rows suffice for these transitions.
fn distance(a: &[char], b: &[char], limit: usize) -> Option<usize> {
    debug_assert!(a.len() <= EDIT_LEN && (1..=2).contains(&limit));
    if a.len().abs_diff(b.len()) > limit {
        return None;
    }
    // At the first differing scalar a single edit must delete, insert,
    // substitute, or transpose the next pair. Compare the remaining suffix
    // directly. Only ambiguous two-edit candidates need the distance matrix.
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (left, right) = (&a[prefix..], &b[prefix..]);
    if left.is_empty() || right.is_empty() {
        return Some(left.len() + right.len());
    }
    let single = match left.len().cmp(&right.len()) {
        std::cmp::Ordering::Less => left == &right[1..],
        std::cmp::Ordering::Greater => &left[1..] == right,
        std::cmp::Ordering::Equal => {
            left[1..] == right[1..]
                || (left.len() > 1
                    && left[0] == right[1]
                    && left[1] == right[0]
                    && left[2..] == right[2..])
        }
    };
    if single {
        return Some(1);
    }
    if limit == 1 {
        return None;
    }
    banded_distance(a, b, limit)
}

fn banded_distance(a: &[char], b: &[char], limit: usize) -> Option<usize> {
    const FAR: u8 = 99;
    let mut rows = [[FAR; EDIT_LEN + 3]; 4];
    for (j, cell) in rows[0][..=limit].iter_mut().enumerate() {
        *cell = j as u8;
    }
    for i in 1..=a.len() {
        let row = i % 4;
        let prev = (i - 1) % 4;
        rows[row].fill(FAR);
        rows[row][0] = i as u8;
        let mut lowest = rows[row][0];
        for j in i.saturating_sub(limit).max(1)..=b.len().min(i + limit) {
            let mut cost = (rows[prev][j] + 1)
                .min(rows[row][j - 1] + 1)
                .min(rows[prev][j - 1] + u8::from(a[i - 1] != b[j - 1]));
            if i >= 2 && j >= 2 {
                let back = (i - 2) % 4;
                if a[i - 2] == b[j - 1] && a[i - 1] == b[j - 2] {
                    cost = cost.min(rows[back][j - 2] + 1);
                }
                if limit == 2 {
                    if j >= 3 && a[i - 2] == b[j - 1] && a[i - 1] == b[j - 3] {
                        cost = cost.min(rows[back][j - 3] + 2);
                    }
                    if i >= 3 && a[i - 3] == b[j - 1] && a[i - 1] == b[j - 2] {
                        cost = cost.min(rows[(i - 3) % 4][j - 2] + 2);
                    }
                }
            }
            rows[row][j] = cost;
            lowest = lowest.min(cost);
        }
        if lowest as usize > limit {
            return None;
        }
    }
    let cost = rows[a.len() % 4][b.len()] as usize;
    (cost <= limit).then_some(cost)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pruned_results_match_full_ranking() {
        let names = [
            "Terminal",
            "Text Editor",
            "Code Editor",
            "Settings",
            "Settings Panel",
            "System Settings",
            "Testing",
            "Settinfs",
            "Settings Tool",
            "Settnigs",
            "Café",
            "System Storage",
        ];
        let index = Index::new(
            (0..300)
                .map(|i| App {
                    id: format!("{i}.desktop").into(),
                    icon: None,
                    name: format!("{} {}", names[i % names.len()], i / names.len()).into(),
                })
                .collect(),
        );
        for input in [
            "t",
            "te",
            "s",
            "term",
            "trem",
            "ed",
            "se",
            "setings",
            "settnigs",
            "settingx",
            "settings",
            "settingspanel",
            "ss",
            "teed",
            "café",
            "absent",
        ] {
            let key = Key::new(input);
            let mut all: Vec<_> = index
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| {
                    entry
                        .key
                        .rank(&key.text, key.mask, Rank::WORST)
                        .map(|rank| (rank, i))
                })
                .collect();
            all.sort_unstable();
            for limit in 1..=MAX_RESULTS {
                let expected: Hits =
                    std::array::from_fn(|i| all.get(i).filter(|_| i < limit).map(|(_, idx)| *idx));
                assert_eq!(
                    index.top(input, limit),
                    expected,
                    "input {input}, limit {limit}"
                );
            }
        }
    }

    #[test]
    fn frecency_tie_breaks_equal_ranks_and_exact_stays_first() {
        let app = |name: &str| App {
            id: format!("{name}.desktop").into(),
            name: name.into(),
            icon: None,
        };
        let mut apps = Index::new(["Alpha", "Alpen", "Term", "Terminal"].map(app).into());
        let results = |index: &Index, input: &str| -> Vec<String> {
            index
                .top(input, MAX_RESULTS)
                .into_iter()
                .flatten()
                .map(|i| index.app(i).name.to_string())
                .collect()
        };
        let mut scores = Scores::new();
        scores.insert("Alpha.desktop".into(), 100);
        scores.insert("Alpen.desktop".into(), 900);
        scores.insert("Term.desktop".into(), 1);
        scores.insert("Terminal.desktop".into(), 800);
        apps.apply_frecency(&scores);
        assert_eq!(results(&apps, ""), ["Alpen", "Terminal", "Alpha", "Term"]);
        // "al" gives both names the same prefix rank, so frecency decides.
        assert_eq!(results(&apps, "al"), ["Alpen", "Alpha", "Terminal"]);
        // A much more frequent prefix match cannot push out an exact match.
        assert_eq!(results(&apps, "term"), ["Term", "Terminal"]);

        let equal = Scores::from([("Alpha.desktop".into(), 10), ("Alpen.desktop".into(), 10)]);
        apps.apply_frecency(&equal);
        assert_eq!(results(&apps, "al"), ["Alpen", "Alpha", "Terminal"]);
        assert_eq!(results(&apps, ""), ["Alpen", "Alpha", "Term", "Terminal"]);
    }

    #[test]
    fn fast_edits_match_banded_distance() {
        let words: Vec<Vec<char>> = (1..256u16)
            .map(|value| {
                (0..value.ilog2())
                    .map(|i| if value & (1 << i) == 0 { 'a' } else { 'β' })
                    .collect()
            })
            .collect();
        for a in &words {
            for b in &words {
                for limit in [1, 2] {
                    let expected = if a.len().abs_diff(b.len()) > limit {
                        None
                    } else {
                        banded_distance(a, b, limit)
                    };
                    assert_eq!(distance(a, b, limit), expected, "{a:?} -> {b:?}, {limit}");
                }
            }
        }
    }

    #[test]
    fn bounded_distance_including_overlapping_edits() {
        for (left, right, expected) in [
            ("", "", Some(0)),
            ("a", "", Some(1)),
            ("abc", "", None),
            ("barve", "brave", Some(1)),
            ("CA", "ABC", Some(2)),
            ("abdcfe", "abcdef", Some(2)),
            ("abcdef", "azced", None),
            ("設定", "定設", Some(1)),
            ("ö", "o", Some(1)),
        ] {
            let a: Vec<_> = left.chars().collect();
            let b: Vec<_> = right.chars().collect();
            for limit in [1, 2] {
                let want = expected.filter(|&d| d <= limit);
                assert_eq!(distance(&a, &b, limit), want, "{left} -> {right}");
                assert_eq!(distance(&b, &a, limit), want, "{right} -> {left}");
            }
        }
    }
}
