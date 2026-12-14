use super::{
    emit,
    ime::Sentences,
    packed::Words,
    student::{Block, MAX, State, Student},
};
use std::{
    collections::HashMap,
    io::{self, Write},
    path::Path,
    time::Instant,
};

const START: u64 = 1;
const SUFFIX: [u64; 3] = [0xffff, 0xffff_ffff, 0xffff_ffff_ffff];

#[derive(Default)]
struct Language {
    counts: HashMap<u64, u32>,
    total: u32,
}
impl Language {
    fn learn(&mut self, text: &str) {
        *self.counts.entry(START).or_default() += 1;
        let mut key = START;
        for (i, ch) in text.chars().chain(['\0']).enumerate() {
            self.total += 1;
            key = (key << 16) | ch as u64;
            for mask in [SUFFIX[0], SUFFIX[1], SUFFIX[2], u64::MAX]
                .into_iter()
                .take(i + 2)
            {
                *self.counts.entry(key & mask).or_default() += 1;
            }
        }
    }
    fn log_prob(&self, prefix: u64, ch: char) -> f32 {
        let count = |k| self.counts.get(&k).copied().unwrap_or_default() as f32;
        let mut p = (count(ch as u64) + 1.) / (self.total as f32 + 65536.);
        for mask in SUFFIX {
            let context = prefix & mask;
            let freq = count(context);
            if freq == 0. {
                break;
            }
            p = (count((context << 16) | ch as u64) + 6. * p) / (freq + 6.);
            if prefix <= mask {
                break;
            }
        }
        p.ln()
    }

    fn beam(&self, sites: &[Vec<(char, f32)>], scale: f32) -> Vec<String> {
        let mut paths = vec![(String::new(), START, 0f32)];
        for (i, site) in sites.iter().enumerate() {
            let mut next = vec![];
            for (parent, (_, history, base)) in paths.iter().enumerate() {
                for &(ch, s) in site {
                    let context = (*history << 16) | ch as u64;
                    let mut v = base + (s - site[0].1);
                    if scale > 0. {
                        v += scale * self.log_prob(*history, ch);
                        if i + 1 == sites.len() {
                            v += scale * self.log_prob(context, '\0');
                        }
                    }
                    next.push((parent, ch, context, v))
                }
            }
            next.sort_by(|a, b| b.3.total_cmp(&a.3));
            paths = next
                .into_iter()
                .take(8)
                .map(|(p, ch, h, s)| {
                    let mut text = paths[p].0.clone();
                    text.push(ch);
                    (text, h, s)
                })
                .collect();
        }
        paths.into_iter().map(|x| x.0).collect()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Variant {
    Full,
    Libime,
    NoLetters,
    NoSentences,
    NoAttention,
    NoHistory,
}

struct Generator {
    variant: Variant,
    language: Language,
    lexicon: Words,
    letters: Student,
    sentences: Block,
}

impl Generator {
    fn generate(&self, sound: &str, prior: &[&str]) -> io::Result<Vec<String>> {
        let parts: Vec<_> = sound.split_whitespace().collect();
        let sites = emit::features(&self.lexicon, &self.letters.stats, sound, &prior.join("|"))?;
        let scores = if matches!(self.variant, Variant::NoLetters | Variant::NoAttention) {
            sites
                .iter()
                .map(|site| site.iter().map(|&(c, _)| (c, 0.)).collect())
                .collect()
        } else {
            emit::score(&self.letters, &sites)
        };
        let weights: &[f32] = if self.variant == Variant::NoHistory {
            &[0.]
        } else {
            &[0., 0.25, 0.6]
        };
        let mut candidates = vec![];
        for w in weights
            .iter()
            .flat_map(|&k| self.language.beam(&scores, k))
            .chain(prior.iter().map(|w| w.to_string()))
        {
            if candidates.iter().any(|(t, _)| t == &w) {
                continue;
            }
            let mut history = START;
            let lm: f32 = if self.variant == Variant::NoHistory {
                0.
            } else {
                w.chars()
                    .chain(['\0'])
                    .map(|c| {
                        let v = self.language.log_prob(history, c);
                        history = (history << 16) | c as u64;
                        v
                    })
                    .sum()
            };
            let local: f32 = w
                .chars()
                .zip(&scores)
                .map(|(ch, s)| s.iter().find(|z| z.0 == ch).map_or(-16., |z| z.1 - s[0].1))
                .sum();
            let rank = prior.iter().position(|v| *v == w).unwrap_or(prior.len()) as f32;
            let score = if matches!(self.variant, Variant::NoSentences | Variant::NoAttention) {
                0.
            } else {
                let Some(x) = self.letters.stats.features(&w, &parts, 0) else {
                    continue;
                };
                self.sentences.score(&x, &mut State::default())
            };
            candidates.push((w, local + 0.5 * score + 0.15 * lm - 1.6 * rank.ln_1p()));
        }
        candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
        Ok(candidates.into_iter().take(5).map(|v| v.0).collect())
    }
}

pub(super) fn predict(
    data: &Path,
    dir: &Path,
    chars: &Path,
    rank: &Path,
    mode: &str,
) -> io::Result<()> {
    let variant = match mode {
        "full" => Variant::Full,
        "libime" => Variant::Libime,
        "no-char" => Variant::NoLetters,
        "no-rank" => Variant::NoSentences,
        "no-net" => Variant::NoAttention,
        "no-lm" => Variant::NoHistory,
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let mut language = Language::default();
    for (text, _, _, learn) in emit::examples(&std::fs::read_to_string(data)?)? {
        if learn && variant != Variant::NoHistory {
            language.learn(text)
        }
    }
    let letters = Student::open(chars)?;
    let Student {
        stats,
        block: sentences,
    } = Student::open(rank)?;
    if letters.stats.counts != stats.counts {
        return Err(io::Error::other("两份模型的字频表不一致"));
    }
    drop(stats);
    let model = Generator {
        variant,
        language,
        lexicon: Words::open(dir)?,
        letters,
        sentences,
    };
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut decoder = Sentences::new(4).ok_or_else(|| io::Error::other("缺少整句模型"))?;
    for line in io::stdin().lines() {
        let line = line?;
        let start = Instant::now();
        if line.is_empty()
            || line.len() > 7 * MAX
            || !line.bytes().all(|b| b.is_ascii_lowercase() || b == b' ')
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let key = line.replace(' ', "'");
        let mut buf = [0; 1024];
        decoder.clear();
        let mut prior = Vec::new();
        let mut paths: Vec<(&str, Vec<&str>)> = Vec::new();
        for (text, sounds) in decoder.decode(&key, &mut buf) {
            let count = sounds.split('\'').count();
            if !(4..=MAX).contains(&count)
                || !text.chars().all(|c| ('一'..='鿿').contains(&c))
                || count != text.chars().count()
                || sounds.split('\'').any(|s| s.len() > 6 || s.is_empty())
                || if key.contains('\'') {
                    sounds != key
                } else {
                    !sounds.bytes().filter(|x| *x != b'\'').eq(key.bytes())
                }
            {
                continue;
            }
            if variant == Variant::Libime {
                prior.push(text);
                continue;
            }
            if let Some((_, w)) = paths.iter_mut().find(|(s, _)| *s == sounds) {
                w.push(text)
            } else if paths.len() < 2 {
                paths.push((sounds, vec![text]))
            }
        }
        if variant == Variant::Libime {
            writeln!(
                output,
                "{}\t0\t{}",
                start.elapsed().as_nanos(),
                prior.join("|")
            )?;
            continue;
        }
        let infer = Instant::now();
        let mut selected = Vec::new();
        for (sounds, words) in paths {
            let mut generated = model.generate(&sounds.replace('\'', " "), &words)?;
            if selected.is_empty() {
                selected = generated
            } else if !generated.is_empty() && !selected.contains(&generated[0]) {
                selected.insert(selected.len().min(3), generated.remove(0));
                selected.truncate(5);
            }
        }
        writeln!(
            output,
            "{}\t{}\t{}",
            start.elapsed().as_nanos(),
            infer.elapsed().as_nanos(),
            selected.join("|")
        )?;
    }
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_word_order_and_sentence_boundaries() {
        let mut language = Language::default();
        for _ in 0..8 {
            language.learn("寒风")
        }
        let scores = vec![vec![('含', 1.), ('寒', 0.5)], vec![('封', 1.), ('风', 0.5)]];
        assert_eq!(language.beam(&scores, 0.)[0], "含封");
        assert_eq!(language.beam(&scores, 0.25)[0], "寒风");
        assert_eq!(language.counts[&('寒' as u64)], 8);
        assert_eq!(language.counts[&0], 8);
    }
}
