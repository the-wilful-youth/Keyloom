//! Port of FocusedConflictTests.swift and MatcherComparisonTests.swift.

use std::collections::{HashMap, HashSet};

use keyloom_core::rules::{self, Conflict, ShortcutTable};
use keyloom_core::text::characters;
use keyloom_core::{ShortcutIndex, Trigger, TypingBuffer};

/// Deterministic generator (SplitMix64), so a failure reproduces.
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform enough for a test: `lo..=hi`.
    fn int(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next() % (hi - lo + 1) as u64) as usize
    }
    fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }
}

// Few distinct pieces, so prefixes, suffixes, infixes and duplicates are frequent. Includes precomposed and decomposed
// é, a flag, a skin-tone emoji and CJK.
const PIECES: [&str; 10] = ["a", "b", "/", ";", "é", "e\u{301}", "🇺🇸", "👍🏽", "ß", "中"];

fn key(c: &Conflict) -> String {
    format!("{}\u{1}{}\u{1}{}", c.shortcut, c.other, c.reason)
}

fn random_shortcut(rng: &mut SplitMix) -> String {
    (0..rng.int(1, 5))
        .map(|_| PIECES[rng.int(0, PIECES.len() - 1)])
        .collect()
}

fn trigger(rng: &mut SplitMix) -> Trigger {
    if rng.bool() {
        Trigger::Immediate
    } else {
        Trigger::Delimiter
    }
}

#[test]
fn matches_full_scan_as_a_set() {
    let mut rng = SplitMix(0x004B_4559_4C4F_4F4D);
    let mut non_empty = 0;
    for _ in 0..4_000 {
        let mut entries: Vec<(String, Trigger)> = Vec::new();
        for _ in 0..rng.int(0, 12) {
            let shortcut = if !entries.is_empty() && rng.int(0, 3) == 0 {
                entries[rng.int(0, entries.len() - 1)].0.clone() // duplicate
            } else {
                random_shortcut(&mut rng)
            };
            entries.push((shortcut, trigger(&mut rng)));
        }
        let excluded_index =
            (!entries.is_empty() && rng.bool()).then(|| rng.int(0, entries.len() - 1));
        let mut others = entries.clone();
        let excluded = excluded_index.map(|i| others.remove(i));
        let focus = match rng.int(0, 2) {
            0 if !entries.is_empty() => entries[rng.int(0, entries.len() - 1)].0.clone(),
            1 if !entries.is_empty() => {
                let src = entries[rng.int(0, entries.len() - 1)].0.clone();
                let chars = characters(&src);
                let start = rng.int(0, chars.len() - 1);
                chars[start..rng.int(start + 1, chars.len())].concat()
            }
            _ => random_shortcut(&mut rng),
        };
        let t = trigger(&mut rng);

        let mut all = others.clone();
        all.push((focus.clone(), t));
        let focus_set: HashSet<String> = [focus.clone()].into();
        let expected = rules::conflicts(&all, Some(&focus_set));
        let table = ShortcutTable::new(entries.iter().map(|(s, t)| (s.as_str(), *t)));
        let actual = rules::conflicts_for(
            &focus,
            t,
            &table,
            excluded.as_ref().map(|(s, t)| (s.as_str(), *t)),
        );
        assert_eq!(
            actual.iter().map(key).collect::<HashSet<_>>(),
            expected.iter().map(key).collect::<HashSet<_>>(),
            "entries {entries:?}, excluded {excluded:?}, focus {focus} {t:?}"
        );
        assert_eq!(
            expected.iter().any(|c| c.reason == "duplicate shortcut"),
            actual
                .first()
                .is_some_and(|c| c.reason == "duplicate shortcut")
        );
        if !expected.is_empty() {
            non_empty += 1;
        }
    }
    assert!(non_empty > 500, "{non_empty}");
}

#[test]
fn known_cases() {
    let table = ShortcutTable::new([("/email", Trigger::Immediate), ("/sig", Trigger::Delimiter)]);
    let others = |c: Vec<Conflict>| c.into_iter().map(|c| c.other).collect::<Vec<_>>();
    assert_eq!(
        others(rules::conflicts_for("/e", Trigger::Immediate, &table, None)),
        ["/email"]
    );
    assert!(rules::conflicts_for("/e", Trigger::Delimiter, &table, None).is_empty());
    assert!(
        rules::conflicts_for(
            "/email",
            Trigger::Immediate,
            &table,
            Some(("/email", Trigger::Immediate))
        )
        .is_empty()
    );
    assert_eq!(
        rules::conflicts_for("/email", Trigger::Immediate, &table, None)[0].reason,
        "duplicate shortcut"
    );
    assert_eq!(
        others(rules::conflicts_for(
            "sig",
            Trigger::Immediate,
            &table,
            None
        )),
        ["/sig"]
    );
}

/// Reverse trie used only for this comparison: walk the buffer backwards from the last character.
#[derive(Default)]
struct Node {
    next: HashMap<String, Node>,
    value: Option<String>,
}

fn trie_match(root: &Node, window: &[String]) -> Option<String> {
    let (mut n, mut best) = (root, None);
    for c in window.iter().rev() {
        let Some(m) = n.next.get(c) else { break };
        n = m;
        if n.value.is_some() {
            best = n.value.clone(); // keep walking: longest wins
        }
    }
    best
}

/// The hash-per-length matcher finds exactly what a reverse trie finds. Run with `cargo test --release -- --ignored`.
#[test]
#[ignore = "performance comparison (KEYLOOM_PERF in Swift)"]
fn matcher_comparison() {
    let mut rng = SplitMix(42);
    let alphabet = characters("abcdefghijklmnopqrstuvwxyz ;/.,é日👩🏽‍💻");
    for count in [10, 100, 1_000, 10_000] {
        let map: HashMap<String, String> = (0..count)
            .map(|i| (format!(";g{i:05}"), format!("body {i}")))
            .collect();
        let idx = ShortcutIndex::from_pairs(map.clone());
        let mut root = Node::default();
        for (k, v) in &map {
            let mut n = &mut root;
            for c in characters(k).into_iter().rev() {
                n = n.next.entry(c.to_owned()).or_default();
            }
            n.value = Some(v.clone());
        }
        let mut typed: Vec<String> = Vec::new();
        for _ in 0..200_000 {
            if rng.int(0, 39) == 0 {
                typed.extend(
                    characters(&format!(";g{:05}", rng.int(0, count - 1)))
                        .into_iter()
                        .map(str::to_owned),
                );
            } else {
                typed.push(alphabet[rng.int(0, alphabet.len() - 1)].to_owned());
            }
        }
        let (mut buf, mut window) = (
            TypingBuffer::new(idx.buffer_capacity()),
            Vec::<String>::new(),
        );
        let (mut hits_a, mut hits_b) = (0, 0);
        let t = std::time::Instant::now();
        for c in &typed {
            buf.append(c);
            if idx.find_match(&buf).is_some() {
                hits_a += 1;
                buf.reset();
            }
        }
        let ta = t.elapsed();
        let t = std::time::Instant::now();
        for c in &typed {
            window.push(c.clone());
            if window.len() > idx.buffer_capacity() {
                window.remove(0);
            }
            if trie_match(&root, &window).is_some() {
                hits_b += 1;
                window.clear();
            }
        }
        let tb = t.elapsed();
        let n = typed.len() as u32;
        println!(
            "MATCHER snippets={count} keystrokes={n} hash-per-length={:?} reverse-trie={:?} hits={hits_a}/{hits_b}",
            ta / n,
            tb / n
        );
        assert_eq!(hits_a, hits_b);
    }
}
