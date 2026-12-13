use super::{Step, WIDTH, entire, protected};
use crate::keyboard::{Choice, Mode, PAGE, han, preserves_markers, spelling::near};

#[derive(Clone, Copy)]
struct Arc<'a> {
    to: usize,
    sound: &'a str,
    penalty: f32,
}
#[derive(Clone, Default)]
struct State {
    text: String,
    code: String,
    pos: usize,
    changed: bool,
    score: f32,
}

fn penalty(a: &[u8], b: &[u8]) -> Option<f32> {
    let i = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    match (&a[i..], &b[i..]) {
        ([], []) => Some(0.),
        ([x, y, rest @ ..], [u, v, tail @ ..]) if x == v && y == u && rest == tail => Some(0.22),
        ([x, rest @ ..], [y, tail @ ..]) if rest == tail && near(*x, *y) => Some(1.6),
        ([x, rest @ ..], tail) if rest == tail => {
            Some(if i > 0 && a[i - 1] == *x { 0.12 } else { 1.45 })
        }
        (rest, [_, tail @ ..]) if rest == tail => Some(1.3),
        _ => None,
    }
}

fn graph<'a>(raw: &str, options: &'a [String]) -> (Vec<Vec<Arc<'a>>>, Vec<[u8; 2]>) {
    let n = raw.len();
    let mut routes = vec![Vec::new(); n + 1];
    let find = |s: &[u8]| {
        options
            .binary_search_by(|word| word.as_bytes().cmp(s))
            .ok()
            .map(|k| options[k].as_str())
    };
    let same_initial = |start: usize| {
        let c = raw.as_bytes()[start];
        let first = options.partition_point(|s| s.as_bytes()[0] < c);
        let last = options.partition_point(|s| s.as_bytes()[0] <= c);
        &options[first..last]
    };
    let mut reachable = vec![false; n + 1];
    reachable[0] = true;
    for start in 0..n {
        if reachable[start] {
            for s in same_initial(start) {
                if raw[start..].starts_with(s) {
                    reachable[start + s.len()] = true;
                }
            }
        }
    }

    let mut len = vec![[99; 2]; n + 1];
    if !reachable[n]
        && (n.saturating_sub(5)..n).any(|start| {
            reachable[start]
                && same_initial(start)
                    .iter()
                    .any(|sound| sound.starts_with(&raw[start..]))
        })
    {
        return (routes, len);
    }
    len[n] = [0; 2];
    for start in (0..n).rev() {
        for sound in if reachable[start] {
            options
        } else {
            same_initial(start)
        } {
            let k = sound.len();
            if !reachable[start] {
                if raw[start..].starts_with(sound) && len[start + k][0] < 16 {
                    len[start][0] = len[start][0].min(1 + len[start + k][0]);
                    routes[start].push(Arc {
                        to: start + k,
                        sound,
                        penalty: 0.,
                    });
                }
                continue;
            }
            for end in (start + (k - 1).max(1))..=(start + k + 1).min(n) {
                if len[end][0] >= 16 && len[end][1] >= 16 {
                    continue;
                }
                let Some(loss) = penalty(&raw.as_bytes()[start..end], sound.as_bytes()) else {
                    continue;
                };
                let typo = usize::from(loss > 0.);
                if len[end][1 - typo] >= 16 {
                    continue;
                }
                for j in typo..=1 {
                    len[start][j] = len[start][j].min(1 + len[end][j - typo]);
                }
                routes[start].push(Arc {
                    to: end,
                    sound,
                    penalty: loss,
                });
            }
        }
        // A transposition across a syllable boundary consumes both arcs as one edit.
        if reachable[start] && !reachable[n] {
            let mut chunk = [0; 12];
            let end = (n - start).min(chunk.len());
            chunk[..end].copy_from_slice(&raw.as_bytes()[start..start + end]);
            for cut in 1..=6.min(end - 1) {
                if chunk[cut - 1] == chunk[cut] {
                    continue;
                }
                chunk.swap(cut - 1, cut);
                if let Some(first) = find(&chunk[..cut]) {
                    for stop in cut + 1..=end.min(cut + 6) {
                        let after = len[start + stop][0];
                        if after > 14 {
                            continue;
                        }
                        if let Some(second) = find(&chunk[cut..stop]) {
                            let mid = routes.len();
                            routes.push(vec![Arc {
                                to: start + stop,
                                sound: second,
                                penalty: 0.,
                            }]);
                            routes[start].push(Arc {
                                to: mid,
                                sound: first,
                                penalty: 0.22,
                            });
                            len.push([1 + after; 2]);
                            len[start][1] = len[start][1].min(2 + after);
                        }
                    }
                }
                chunk.swap(cut - 1, cut);
            }
        }
        routes[start].sort_by_key(|r| (r.to, r.sound));
    }
    (routes, len)
}
impl Step {
    fn repairs(&mut self, prefix: &str, raw: &str) -> Vec<(String, String, f32)> {
        let keys = self.syllables.clone();
        let (graph, suffix) = graph(raw, &keys);
        if !(4..=15).contains(&suffix[0][1]) {
            return vec![];
        }
        let mut beam = vec![State::default()];
        let mut done = vec![];
        for _ in 0..=16 {
            if beam.is_empty() {
                break;
            }
            let stems = beam.iter().map(|x| x.text.as_str()).collect::<Vec<_>>();
            let indices = self.states(prefix, &stems);
            let mut next = [vec![], vec![]];
            for (i, s) in beam.iter().enumerate() {
                let node = *indices[i].last().unwrap();
                if s.pos == raw.len() {
                    let score = s.score + 1.24 * self.boundary(node);
                    done.push((s.text.clone(), s.code.clone(), score));
                    continue;
                }
                for arc in &graph[s.pos] {
                    if s.changed && arc.penalty > 0. {
                        continue;
                    }
                    let used = usize::from(s.changed || arc.penalty > 0.);
                    let rem = suffix[arc.to][1 - used];
                    if rem >= 16 {
                        continue;
                    }
                    for &(c, prior) in
                        self.sounds[arc.sound]
                            .iter()
                            .take(if arc.penalty > 0. { 18 } else { 38 })
                    {
                        let score = s.score + self.logit(node, c) + 0.62 * prior - arc.penalty;
                        next[used].push((score - 4.1 * rem as f32, score, i, c, arc));
                    }
                }
            }
            let mut new: Vec<State> = vec![];
            for (used, choices) in next.iter_mut().enumerate() {
                let max = if used == 0 { 4 } else { 10 };
                let order = |a: &(f32, f32, usize, char, &Arc),
                             b: &(f32, f32, usize, char, &Arc)| {
                    b.0.total_cmp(&a.0)
                };
                if choices.len() > max * 3 {
                    choices.select_nth_unstable_by(max * 3, order);
                    choices.truncate(max * 3);
                }
                choices.sort_by(order);
                let stop = new.len() + max;
                for &(_, score, i, c, arc) in choices.iter() {
                    let mut s = beam[i].clone();
                    s.text.push(c);
                    s.code.push_str(arc.sound);
                    s.pos = arc.to;
                    s.changed = used > 0;
                    s.score = score;
                    if new
                        .iter()
                        .all(|v| v.text != s.text || v.pos != s.pos || v.changed != s.changed)
                    {
                        new.push(s)
                    }
                    if new.len() == stop {
                        break;
                    }
                }
            }
            beam = new;
        }
        done.sort_by(|a, b| b.2.total_cmp(&a.2));
        done
    }

    pub(in crate::keyboard) fn repair(
        &mut self,
        prefix: &str,
        raw: &str,
        items: &mut Vec<Choice>,
        exact: bool,
    ) {
        if !(11..=42).contains(&raw.len())
            || self.positions.len() / WIDTH < 29
            || !raw.bytes().all(|b| b.is_ascii_lowercase())
            || !b"aeiouvngr".contains(raw.as_bytes().last().unwrap())
            || raw.bytes().filter(|b| b"aeiouv".contains(b)).count() < 4
        {
            return;
        }
        let current = items
            .first()
            .filter(|c| entire(c, raw.len()) && c.text != raw);
        if current.is_some_and(|c| !han(&c.text) || c.alternate_split) {
            return;
        }
        let prefix = crate::text::tail(prefix, 12);
        if self.cache.nodes.len() > 180 || self.cache.prefix != prefix {
            self.clear();
            self.cache.prefix = prefix.to_owned();
        }
        let mut baseline = f32::NEG_INFINITY;
        if let Some(first) = current {
            let w = &first.text;
            let n = w.chars().count();
            if !(5..=15).contains(&n) || !w.chars().all(|x| self.chars.contains_key(&x)) {
                return;
            }
            let path = self.states(prefix, &[w]).pop().unwrap();
            baseline = w
                .chars()
                .enumerate()
                .map(|(i, c)| self.logit(path[i], c))
                .sum::<f32>()
                + 1.24 * self.boundary(path[n]);
            if exact && baseline >= -5.12 * n as f32 {
                return;
            }
        } else if exact {
            return;
        }
        let pool = self.repairs(prefix, raw);

        if let Some((_, _, s)) = pool.iter().find(|x| x.1 == raw) {
            baseline = baseline.max(*s);
        }
        let mut corrections = vec![];
        let runner = pool
            .first()
            .and_then(|winner| pool.iter().find(|x| x.1 != winner.1))
            .map(|x| x.2);
        let mut win = false;
        for (text, code, score) in pool {
            if raw == code
                || score < baseline - 0.8
                || corrections.iter().any(|c: &Choice| c.text == text)
                || items.iter().any(|v| v.text == text)
            {
                continue;
            }
            let n = text.chars().count() as f32;
            if n < 4. || score < -6.3 * n {
                continue;
            }
            if corrections.is_empty() {
                let clear = if baseline.is_finite() {
                    score > baseline + 4.65
                } else {
                    runner.is_some_and(|second| score > second + 1.1) && protected(&text).is_empty()
                };
                win = score >= -5.8 * n
                    && clear
                    && current.map_or_else(
                        || protected(&text).is_empty(),
                        |v| preserves_markers(&v.text, &text),
                    );
            }
            let mut fix = Choice::new(text, Mode::Full);
            fix.corrected = code;
            corrections.push(fix);
            if corrections.len() == 3 {
                break;
            }
        }
        if !corrections.is_empty() {
            if items.is_empty() {
                items.push(Choice::new(raw.to_owned(), Mode::Full));
            }
            insert(items, corrections, exact, win);
        }
    }
}

fn insert(items: &mut Vec<Choice>, mut fixes: Vec<Choice>, exact: bool, win: bool) {
    if win {
        items.insert(0, fixes.remove(0));
    }
    let pos = if exact {
        PAGE
    } else if win {
        1
    } else {
        2
    };
    let pos = pos.min(items.len());
    items.splice(pos..pos, fixes);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_spelling_keeps_the_first_page() {
        let words = |s: &str| {
            s.chars()
                .map(|c| Choice::new(c.to_string(), Mode::Full))
                .collect()
        };
        let mut items = words("甲乙丙丁戊己");
        insert(&mut items, words("庚辛壬"), true, false);
        assert!(
            items
                .iter()
                .map(|v| v.text.as_str())
                .eq(["甲", "乙", "丙", "丁", "戊", "庚", "辛", "壬", "己"])
        );
    }

    #[test]
    fn one_edit_budget() {
        for raw in ["jao", "jiiao", "jaio", "jiso", "jizao"] {
            assert!(penalty(raw.as_bytes(), b"jiao").is_some(), "{raw}");
        }
        assert_eq!(penalty(b"jiao", b"jiao"), Some(0.));
        assert_eq!(penalty(b"jiep", b"jiao"), None);
        assert_eq!(penalty(b"jiaa", b"jiao"), None);
    }
    #[test]
    fn across_syllables() {
        let keys = ["jin", "tian"].map(str::to_owned);
        let (arcs, remaining) = graph("jitnian", &keys);
        let first = arcs[0]
            .iter()
            .find(|a| a.sound == "jin" && a.to > 7)
            .unwrap();
        assert_eq!(remaining[0], [99, 2]);
        let next = arcs[first.to][0];
        assert_eq!((next.sound, next.to, next.penalty), ("tian", 7, 0.));
        assert_eq!(graph("jiitniaan", &keys).1[0], [99; 2]);
    }
}
