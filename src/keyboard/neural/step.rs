mod repair;
use super::super::{Choice, Reading, Span, markers, protected, sentence::quantities_match};
use super::{Layer, Linear, Norm};
use std::{collections::HashMap, fs::File, io::Read, path::Path};

const WIDTH: usize = 256;
type Beam = Vec<(String, f32)>;

fn verified(path: &Path, digest: &str) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    if !path.is_file() {
        return None;
    }
    File::open(path)
        .ok()?
        .take(8_300_000)
        .read_to_end(&mut data)
        .ok()?;
    let actual = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, &data)?;
    (actual.as_str() == digest).then_some(data)
}

// The pinned ORT graph stores its initializers in a FlatBuffers vector.
fn tensors(data: &[u8]) -> Option<HashMap<&str, &[u8]>> {
    let read = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    let field = |base: usize, slot: usize| {
        let offset = base.wrapping_sub_signed(read(base) as i32 as isize) + slot;
        let at = base + u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap()) as usize;
        at + read(at)
    };
    let bytes = |at: usize| &data[at + 4..][..read(at)];
    let root = read(0);
    let init = field(field(field(root, 6), 18), 4);
    let mut result = HashMap::new();
    for i in 0..read(init) {
        let p = init + 4 + 4 * i;
        let t = p + read(p);
        let name = std::str::from_utf8(bytes(field(t, 4))).ok()?;
        result.insert(name, bytes(field(t, 12)));
    }
    Some(result)
}

#[derive(Default)]
struct Cache {
    prefix: String,
    history: Vec<(String, Beam)>,
    nodes: HashMap<(usize, usize), usize>,
    states: Vec<f32>,
    past: [Vec<f32>; 6],
}

pub struct Step {
    syllables: std::rc::Rc<[String]>,
    chars: HashMap<char, usize>,
    sounds: HashMap<String, Vec<(char, f32)>>,
    embed: Vec<u8>,
    origin: f32,
    factor: f32,
    positions: Vec<f32>,
    layers: Vec<Layer>,
    norm: Norm,
    cache: Cache,
}

impl Step {
    pub fn load(dir: &Path) -> Option<Self> {
        #[cfg(target_arch = "x86_64")]
        let enabled = super::accelerated();
        #[cfg(not(target_arch = "x86_64"))]
        let enabled = false;
        if !enabled {
            return None;
        }
        let data = verified(
            &dir.join("lm_step.ort"),
            "e036febfb8f7bdf941f1637be127ff539ea95b937a4c2a27f4c6ab897138fc6c",
        )?;
        let vocab = verified(
            &dir.join("vocab.json"),
            "d7fb2e70de9f0c2c65b822a8fbf604655bfef6d0dcd8f1975d73f1cd5ea7f038",
        )?;
        let vocab: serde_json::Value = serde_json::from_slice(&vocab).ok()?;
        let chars = vocab["tokens"]
            .as_array()?
            .iter()
            .enumerate()
            .skip(3)
            .filter_map(|(i, v)| Some((v.as_str()?.chars().next()?, i)))
            .collect();
        let t = tensors(&data)?;
        let floats = |name: &str| {
            t[name]
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(f32::from_le_bytes)
                .collect::<Vec<_>>()
        };
        let norm = |name: &str| Norm {
            scale: floats(&format!("{name}.weight")),
            bias: floats(&format!("{name}.bias")),
        };
        let layers = (0..6)
            .map(|i| {
                let b = format!("model.blocks.{i}");
                let linear = |name: &str, slot: usize| {
                    let key = format!("onnx::MatMul_{}", 855 + 23 * i + slot);
                    let bias = floats(&format!("{b}.{name}.bias"));
                    let w = t[format!("{key}_quantized").as_str()];
                    let scale = floats(&format!("{key}_scale"))[0];
                    let k = w.len() / bias.len();
                    let mut rows = vec![0; w.len()];
                    for (j, x) in w.chunks_exact(bias.len()).enumerate() {
                        for (r, &a) in x.iter().enumerate() {
                            rows[r * k + j] = a ^ 128;
                        }
                    }
                    let mut layer = Linear::new(&rows, vec![scale; bias.len()], bias, k);
                    layer.offset = 128 - i32::from(t[format!("{key}_zero_point").as_str()][0]);
                    layer
                };
                Layer {
                    ln1: norm(&format!("{b}.ln1")),
                    ln2: norm(&format!("{b}.ln2")),
                    qkv: linear("qkv", 0),
                    proj: linear("proj", 12),
                    fc: linear("mlp.0", 13),
                    out: linear("mlp.2", 14),
                }
            })
            .collect();
        let position = f32::from(t["model.positions.weight_zero_point"][0]);
        let scale = floats("model.positions.weight_scale")[0];
        let sounds = readings(
            &verified(
                &dir.join("zi.dict.yaml"),
                "72d19be950e11a71688b1991534f35ddc9a56fcbf6692baa7524cdf8be478777",
            )?,
            &chars,
        )?;
        let mut syllables: Vec<_> = sounds
            .keys()
            .filter(|x| x.bytes().any(|a| b"aeiouv".contains(&a)))
            .cloned()
            .collect();
        syllables.sort_unstable();
        Some(Self {
            syllables: syllables.into(),
            chars,
            sounds,
            embed: t["model.chars.weight_quantized"].to_vec(),
            origin: f32::from(t["model.chars.weight_zero_point"][0]),
            factor: floats("model.chars.weight_scale")[0],
            positions: t["model.positions.weight_quantized"]
                .iter()
                .zip(floats("onnx::Add_846").into_iter().cycle())
                .map(|(&p, b)| (f32::from(p) - position) * scale + b)
                .collect(),
            layers,
            norm: norm("model.ln_f"),
            cache: Cache::default(),
        })
    }

    pub fn clear(&mut self) {
        self.cache = Cache::default()
    }

    fn embedding(&self, token: usize) -> impl Iterator<Item = f32> + '_ {
        self.embed[token * WIDTH..][..WIDTH]
            .iter()
            .map(|&x| (x as f32 - self.origin) * self.factor)
    }

    fn states(&mut self, prefix: &str, words: &[&str]) -> Vec<Vec<usize>> {
        let mut paths = vec![];
        let mut x = vec![];
        let mut result = vec![];
        let offset = prefix.chars().count();
        for word in words {
            let mut parent = usize::MAX;
            let mut path = Vec::new();
            let seq = prefix
                .chars()
                .chain(word.chars())
                .map(|c| self.chars.get(&c).copied().unwrap_or(1));
            for (pos, t) in std::iter::once(2).chain(seq).enumerate() {
                let key = (parent, t);
                if let Some(&saved) = self.cache.nodes.get(&key) {
                    parent = saved;
                    path.push(parent);
                } else {
                    parent = self.cache.nodes.len();
                    self.cache.nodes.insert(key, parent);
                    path.push(parent);
                    paths.push(path.clone());
                    x.extend(
                        self.embedding(t)
                            .zip(&self.positions[pos * WIDTH..])
                            .map(|(a, b)| a + b),
                    );
                }
            }
            result.push(path.split_off(offset));
        }
        if !x.is_empty() {
            for (layer, kv) in self.layers.iter().zip(&mut self.cache.past) {
                layer.append(&mut x, &paths, WIDTH, 64, kv);
            }
            self.cache.states.extend(self.norm.run(&x));
        }
        result
    }

    fn logit(&self, parent: usize, c: char) -> f32 {
        let mut dot = [0f32; 8];
        let token = self.chars[&c];
        let a = &self.embed[token * WIDTH..][..WIDTH];
        let b = &self.cache.states[parent * WIDTH..][..WIDTH];
        for (x, y) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
            for k in 0..8 {
                dot[k] += (x[k] as f32 - self.origin) * y[k];
            }
        }
        dot.iter().sum::<f32>() * self.factor
    }

    fn boundary(&self, node: usize) -> f32 {
        let boundary = ['。', '！', '？', '，', '…', '\n'].map(|c| {
            self.chars
                .get(&c)
                .map_or(f32::NEG_INFINITY, |_| self.logit(node, c))
        });
        super::logsumexp(&boundary)
    }

    fn prepare(&mut self, prefix: &str) {
        if self.cache.prefix != prefix || self.cache.nodes.len() > 300 {
            self.clear();
            self.cache.prefix = prefix.to_owned();
        }
        if self.cache.nodes.is_empty() {
            self.cache.states.reserve_exact(WIDTH * 512);
            for kv in &mut self.cache.past {
                kv.reserve_exact(2 * WIDTH * 512);
            }
        }
    }

    fn generate(&mut self, prefix: &str, sounds: &[&str]) -> Beam {
        self.prepare(prefix);
        let shared = self
            .cache
            .history
            .iter()
            .zip(sounds)
            .take_while(|((last, _), sound)| last == **sound)
            .count();
        self.cache.history.truncate(shared);
        let mut beam = self
            .cache
            .history
            .last()
            .map(|v| v.1.clone())
            .unwrap_or_else(|| vec![(String::new(), 0.)]);
        for (i, sound) in sounds.iter().enumerate().skip(shared) {
            let prefixes: Vec<_> = beam.iter().map(|(w, _)| w.as_str()).collect();
            let indices = self.states(prefix, &prefixes);
            let mut next = Vec::new();
            for (pos, (_, score)) in beam.iter().enumerate() {
                for &(c, prior) in &self.sounds[*sound] {
                    let value = score + self.logit(indices[pos][i], c) + 0.52 * prior;
                    next.push((pos, c, value))
                }
            }
            let order = |a: &(usize, char, f32), b: &(usize, char, f32)| b.2.total_cmp(&a.2);
            if next.len() > 6 {
                next.select_nth_unstable_by(6, order);
                next.truncate(6)
            }
            next.sort_by(order);
            beam = next
                .into_iter()
                .map(|(pos, c, score)| {
                    let mut w = beam[pos].0.clone();
                    w.push(c);
                    (w, score)
                })
                .collect();
            self.cache.history.push((sound.to_string(), beam.clone()));
        }
        beam
    }

    pub fn promote(&mut self, prefix: &str, r: &mut Reading) {
        let syllables: Vec<_> = r.hint.split_whitespace().collect();
        let n = syllables.len();
        if !(4..=16).contains(&n)
            || syllables.iter().any(|s| !self.sounds.contains_key(*s))
            || r.choices.first().is_none_or(|c| c.alternate_split)
        {
            return;
        }
        let prefix = crate::text::tail(prefix, 12);

        if prefix.chars().count() + n >= self.positions.len() / WIDTH {
            return;
        }
        let original = &r.choices[0].text;
        let native: Vec<_> = r
            .choices
            .iter()
            .take(10)
            .filter(|c| {
                entire(c, r.n)
                    && !c.alternate_split
                    && c.text.chars().count() == n
                    && c.text.chars().all(|x| self.chars.contains_key(&x))
            })
            .map(|c| c.text.as_str())
            .collect();
        if native.first().copied() != Some(original.as_str()) {
            return;
        }
        let generated = self.generate(prefix, &syllables);
        let mut words = native.clone();
        words.extend(
            generated
                .iter()
                .map(|(w, _)| w.as_str())
                .filter(|w| !native.contains(w)),
        );
        let mut joined = Vec::new();
        if n >= 5
            && let Some((best, _)) = generated.first()
        {
            for source in native.iter().take(3) {
                if let Some(text) = splice(source, best)
                    && !words.contains(&text.as_str())
                    && !joined.contains(&text)
                {
                    joined.push(text);
                }
            }
        }
        words.extend(joined.iter().map(String::as_str));
        let paths = self.states(prefix, &words);
        let mut pool = Vec::new();
        for (i, (&w, path)) in words.iter().zip(paths).enumerate() {
            let mut score = 0.;
            for (j, c) in w.chars().enumerate() {
                let prior = self.sounds[syllables[j]]
                    .iter()
                    .find(|x| x.0 == c)
                    .map_or(0., |x| x.1);
                score += 0.684 * self.logit(path[j], c) + 0.44 * prior;
            }
            let rank = if i < native.len() { i + 1 } else { 11 };
            score += 1.059 * self.boundary(path[n]) - 0.813 * (rank as f32).ln();
            pool.push((w, score));
        }
        let base = pool[0].1;
        pool.sort_by(|a, b| b.1.total_cmp(&a.1));
        if !confident(original, pool[0].0, pool[0].1 - base)
            && !consensus(original, &pool, base, &joined)
        {
            let at = pool.iter().position(|x| x.0 == original).unwrap();
            pool[..=at].rotate_right(1);
        }
        if n == 4 {
            if pool[0].0 != original {
                let first = Choice::new(pool[0].0.to_owned(), r.mode);
                if let Some(k) = r
                    .choices
                    .iter()
                    .position(|v| v.text == first.text && entire(v, r.n))
                {
                    r.choices.swap(0, k);
                } else {
                    let prev = std::mem::replace(&mut r.choices[0], first);
                    r.choices.push(prev);
                }
            }
            return;
        }
        let mut sorted = Vec::new();
        for (text, _) in pool {
            sorted.push(
                r.choices
                    .iter()
                    .find(|v| v.text == text && entire(v, r.n))
                    .cloned()
                    .unwrap_or_else(|| Choice::new(text.to_owned(), r.mode)),
            );
        }
        r.choices
            .retain(|c| !sorted.iter().any(|item| c.text == item.text));
        // Preserve the first page of sentences and keep local choices reachable.
        let rest = sorted.split_off(sorted.len().min(5));
        let at = r.choices.len().min(8);
        r.choices.splice(at..at, rest);
        sorted.append(&mut r.choices);
        r.choices = sorted;
    }
}

fn entire(choice: &Choice, n: usize) -> bool {
    match choice.span {
        Span::All => true,
        Span::Native(_) => false,
        Span::Parsed(consumed) => consumed == n,
    }
}

// Keep the native prefix and try the beam's last differing syllable.
fn splice(source: &str, best: &str) -> Option<String> {
    let mut changes = source
        .char_indices()
        .rev()
        .zip(best.chars().rev())
        .filter(|((_, c), d)| c != d);
    let ((cut, before), after) = changes.next()?;
    changes.next()?;
    let mut text = source.to_owned();
    text.replace_range(cut..cut + before.len_utf8(), after.encode_utf8(&mut [0; 4]));
    Some(text)
}

fn same_negation(a: &str, b: &str) -> bool {
    fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
        crate::text::rx!(r"不要|禁止|[不没别未无勿莫]")
            .find_iter(text)
            .map(|m| (m.start(), m.as_str()))
    }
    words(a).eq(words(b))
}

fn confident(original: &str, next: &str, gain: f32) -> bool {
    if gain < 0.1 || !quantities_match(original, next, gain < 2.) || !same_negation(original, next)
    {
        return false;
    }
    let before = protected(original);
    let after = protected(next);
    let keep = |x: &&str| !"零〇一二三四五六七八九十百千万亿两".contains(*x);
    before == after
        || gain >= 2.
            && before
                .into_iter()
                .filter(keep)
                .eq(after.into_iter().filter(keep))
}

fn consensus(original: &str, pool: &[(&str, f32)], base: f32, joined: &[String]) -> bool {
    let (best, score) = pool[0];
    if score - base < 4.
        || !quantities_match(original, best, true)
        || !same_negation(original, best)
    {
        return false;
    }
    for m in markers().find_iter(original) {
        if best.get(m.range()) != Some(m.as_str()) {
            return false;
        }
    }
    fn marks(text: &str) -> impl Iterator<Item = (usize, &str)> {
        markers().find_iter(text).map(|m| (m.start(), m.as_str()))
    }
    let mut support = 0;
    for (i, &(text, value)) in pool.iter().enumerate() {
        if score - value >= 3. {
            continue;
        }
        if !marks(best).eq(marks(text)) {
            return false;
        }
        if !joined.iter().any(|w| w == text) && !pool[..i].iter().any(|(w, _)| *w == text) {
            support += 1;
        }
    }
    support >= 3
}

fn readings(raw: &[u8], chars: &HashMap<char, usize>) -> Option<HashMap<String, Vec<(char, f32)>>> {
    let mut table = HashMap::<String, HashMap<char, u64>>::new();
    let mut counts = HashMap::new();
    for line in std::str::from_utf8(raw).ok()?.lines() {
        let mut pieces = line.split('\t');
        let (Some(word), Some(sound), Some(count)) = (pieces.next(), pieces.next(), pieces.next())
        else {
            continue;
        };
        let Some(c) = word.chars().next() else {
            continue;
        };
        if word.len() != c.len_utf8() || !chars.contains_key(&c) || !matches!(c, '㐀'..='鿿') {
            continue;
        }
        let Ok(n) = count.parse::<u64>() else {
            continue;
        };
        if n == 0 {
            continue;
        }
        let sound = sound.replace(['ü', 'ǖ', 'ǘ', 'ǚ', 'ǜ'], "v");
        let key: String = glib::normalize(sound, glib::NormalizeMode::Default)
            .chars()
            .filter(|x| x.is_ascii_lowercase())
            .collect();
        *table.entry(key).or_default().entry(c).or_default() += n;
        *counts.entry(c).or_insert(0u64) += n;
    }
    Some(
        table
            .into_iter()
            .map(|(key, items)| {
                let mut chars: Vec<_> = items.into_iter().collect();
                chars.sort_unstable_by_key(|&(c, n)| (std::cmp::Reverse(n), c));
                let short = chars.len() < 4;
                let list = chars
                    .into_iter()
                    .take(52)
                    .filter(|&(_, v)| v >= 2 || short)
                    .map(|(c, n)| (c, (n as f32 / counts[&c] as f32).ln()))
                    .collect();
                (key, list)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_combination_needs_scoring() {
        assert_eq!(
            splice("那家店开们了", "哪家店开门了").as_deref(),
            Some("那家店开门了")
        );
        assert_eq!(splice("那家店开门了", "那家店开们了"), None);
        assert_eq!(splice("那家店开门了", "那家店开门了"), None);
    }

    #[test]
    fn suffix_variants_cannot_introduce_a_negation() {
        for (original, pool) in [
            (
                "李梅来上班",
                [("李没来上班", 9.), ("李没来上斑", 8.), ("李没来上搬", 7.)],
            ),
            (
                "先补发文件",
                [("先不发文件", 9.), ("先不发文健", 8.), ("先不发文建", 7.)],
            ),
            (
                "明天我美时间",
                [
                    ("明天我没时间", 9.),
                    ("明天我没实践", 8.),
                    ("明天我没事件", 7.),
                ],
            ),
        ] {
            assert!(!confident(original, pool[0].0, 90.));
            assert!(!consensus(original, &pool, -90., &[]));
        }
    }

    #[test]
    fn weak_duplicate_or_spliced_endings_do_not_count_as_support() {
        let mut pool = [
            ("明天去吃早餐", 9.),
            ("名天去吃早餐", 3.),
            ("明天去吃早蚕", -40.),
            ("明天去吃枣餐", -60.),
        ];
        let (original, base) = pool[1];
        assert!(!consensus(original, &pool, base, &[]));
        pool[2].1 = 8.;
        pool[3].1 = 6.;
        assert!(!consensus(original, &pool, base, &[]));
        pool[3].1 = 7.;
        assert!(consensus(original, &pool, base, &[]));
        assert!(!consensus(original, &pool, base, &["明天去吃枣餐".into()]));
        pool[3].0 = pool[2].0;
        assert!(!consensus(original, &pool, base, &[]));
    }

    #[test]
    fn protected_insertions_need_a_clear_margin_and_matching_positions() {
        let mut pool = [
            ("我想上午开会", 9.),
            ("我想上午开汇", 8.),
            ("我想上午开惠", 7.),
            ("我想尚武开会", 3.),
        ];
        let original = pool[3].0;
        assert!(consensus(original, &pool, 3., &[]));
        assert!(!consensus(original, &pool, 6., &[]));
        assert!(!consensus(original, &pool[..2], 3., &[]));
        pool[2].0 = "我上午想开会";
        assert!(!consensus(original, &pool, 3., &[]));
        let pool = [
            ("他连上午先网", 9.),
            ("他连上午先往", 8.),
            ("他连上午先王", 7.),
            ("他连上无线网", 6.5),
        ];
        let original = "他连上吴现网";
        assert!(!consensus(original, &pool, 3., &[]));
    }

    #[test]
    fn repairs_can_keep_a_negation_but_never_move_it() {
        assert!(confident("先不发文建", "先不发文件", 3.));
        let pool = [
            ("他不补发文件", 9.),
            ("他不补发文健", 8.),
            ("他不补发文建", 7.),
        ];
        let original = "他补不发文件";
        assert!(!confident(original, pool[0].0, 90.));
        assert!(!consensus(original, &pool, -90., &[]));
    }

    #[test]
    fn agreement_cannot_erase_an_existing_marker_or_quantity() {
        let pool = [
            ("明天去吃早餐", 9.),
            ("明天去吃早蚕", 8.),
            ("明天去吃枣餐", 7.),
        ];
        for original in [
            "明天不吃早餐",
            "明天三点出发",
            "昨天去吃早餐",
            "明天只能选三",
        ] {
            assert!(!consensus(original, &pool, 0., &[]));
        }
    }

    #[test]
    fn uncertainty_may_not_erase_units_or_reverse_intent() {
        for (original, candidate) in [
            ("请转三十元", "请转三十园"),
            ("下午三点钟", "下午三典钟"),
            ("第七次会议", "地七次会议"),
            ("不要取消预订", "需要取消预订"),
            ("今天走了一万多步", "今天走了一万多不"),
            ("周一下午三点", "周三下午一点"),
        ] {
            for margin in [0.15, 90.] {
                assert!(!confident(original, candidate, margin));
            }
        }
        assert!(!confident("我还没忙万", "我还没忙完", 0.5));
        assert!(confident("我还没忙万", "我还没忙完", 3.));
    }

    #[test]
    fn a_prefix_is_not_a_sentence_even_if_it_has_the_right_number_of_characters() {
        use crate::keyboard::{Decoder, Mode};
        let mut decoder = Decoder::new().unwrap();
        let keys = "ershisijieqian";
        let r = decoder.lookup(keys, Mode::Full, 20, true).unwrap();
        let part = r.choices.iter().find(|v| v.text == "二十四节气").unwrap();
        assert_eq!(part.text.chars().count(), r.hint.split_whitespace().count());
        assert!(!entire(part, r.n));
        let offset = decoder.consumed(keys, r.mode, part.span).unwrap();
        assert_eq!(&keys[offset..], "an");
    }

    fn tiny() -> Step {
        let chars = HashMap::from([('在', 3), ('再', 4), ('见', 5), ('建', 6)]);
        Step {
            chars,
            syllables: Default::default(),
            sounds: HashMap::from([
                ("zai".into(), vec![('在', -0.2), ('再', -0.8)]),
                ("jian".into(), vec![('见', -0.1), ('建', -0.7)]),
            ]),
            embed: (0..7 * WIDTH)
                .map(|i| ((i * 37 + i / WIDTH * 13) % 251) as u8)
                .collect(),
            origin: 125.,
            factor: 0.001,
            positions: vec![0.; WIDTH * 16],
            layers: vec![],
            norm: Norm {
                scale: vec![1.; WIDTH],
                bias: vec![0.; WIDTH],
            },
            cache: Cache::default(),
        }
    }

    #[test]
    fn cached_search_tracks_edits_and_context() {
        let mut step = tiny();
        for (prefix, sounds) in [
            ("", "zai jian"),
            ("", "zai jian zai"),
            ("", "zai"),
            ("", "zai zai"),
            ("在", "zai zai"),
            ("再", "zai jian"),
        ] {
            let syllables: Vec<_> = sounds.split_whitespace().collect();
            assert_eq!(
                step.generate(prefix, &syllables),
                tiny().generate(prefix, &syllables)
            );
        }
        step.clear();
        assert!(
            step.cache.nodes.is_empty()
                && step.cache.history.is_empty()
                && step.cache.prefix.is_empty()
        );
    }

    #[test]
    fn rejects_unrecognized_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("lm_step.ort"), [0; 16]).unwrap();
        assert!(Step::load(dir.path()).is_none());
    }
}
