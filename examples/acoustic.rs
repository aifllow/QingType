use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::time::Instant;

#[path = "acoustic/joint.rs"]
mod joint;
#[path = "acoustic/local.rs"]
mod local;

const TEMPERATURE: f64 = 1.05;
const BEAM: usize = 48;

type Frame = Vec<(u32, f64)>;

#[derive(Clone, Default, Ord, PartialOrd, Eq, PartialEq, Debug)]
struct Word(String, u32, u32);

impl Word {
    fn flush<F: FnMut(Word)>(&mut self, emit: &mut F) {
        if !self.0.is_empty() {
            emit(std::mem::take(self));
        }
    }

    fn update<F: FnMut(Word)>(&mut self, s: &str, i: u32, mut emit: F) {
        for b in s.bytes() {
            if !b.is_ascii_alphabetic() {
                self.flush(&mut emit)
            } else {
                if self.0.is_empty() {
                    self.1 = i;
                }
                self.0.push(b.to_ascii_lowercase() as char);
                self.2 = i;
            }
        }
    }
}

fn greedy(labels: &[String], frames: &[Frame]) -> Vec<(String, u32, u32)> {
    let mut out = Vec::new();
    let mut prev = 0;
    let mut word = Word::default();
    let mut save = |Word(s, l, r)| out.push((s, l, r));
    for (i, frame) in frames.iter().enumerate() {
        let token = frame[0].0;
        if token != 0 && token != prev {
            word.update(&labels[token as usize], i as u32, &mut save);
        }
        prev = token;
    }
    word.flush(&mut save);
    out
}

// Keep only the current word and most recent raw token in each state. Sum over all older CTC paths.
fn masses(labels: &[String], frames: &[Frame], beam: usize) -> Vec<(String, u32, u32, f64)> {
    let mut out = BTreeMap::<Word, f64>::new();
    let mut states = vec![((Word::default(), 0u32), 1.)];
    for (i, frame) in frames.iter().enumerate() {
        let mut next = BTreeMap::<(Word, u32), f64>::new();
        let mut probs: Vec<_> = frame
            .iter()
            .filter(|(_, p)| *p > -7.5)
            .map(|&(token, score)| {
                // "go!" closes a word but must still suppress an immediate CTC
                // repeat. Only pure delimiters can merge with blank.
                let label = &labels[token as usize];
                let prev = if label.bytes().any(|b| b.is_ascii_alphabetic()) {
                    token
                } else {
                    0
                };
                (token, prev, (score / TEMPERATURE).exp())
            })
            .collect();
        let sum: f64 = probs.iter().map(|p| p.2).sum();
        for (_, _, p) in &mut probs {
            *p /= sum;
        }
        for ((pending, last), score) in states {
            for &(token, prev, p) in &probs {
                let v = score * p;
                if v < 1e-7 {
                    continue;
                }
                let mut w = pending.clone();
                if token != 0 && token != last {
                    w.update(&labels[token as usize], i as u32, |done| {
                        *out.entry(done).or_default() += v
                    });
                }
                *next.entry((w, prev)).or_default() += v;
            }
        }
        states = next.into_iter().collect();
        if states.len() > beam {
            states.select_nth_unstable_by(beam, |a, b| b.1.total_cmp(&a.1));
            states.truncate(beam);
        }
        let sum: f64 = states.iter().map(|x| x.1).sum();
        for (_, v) in &mut states {
            *v /= sum;
        }
    }
    for ((w, _), v) in states {
        if !w.0.is_empty() {
            *out.entry(w).or_default() += v;
        }
    }
    out.into_iter()
        .filter(|(_, v)| *v > 0.0004)
        .map(|(Word(w, l, r), v)| (w, l, r, (v * 1e6).round() / 1e6))
        .collect()
}

fn vocabulary(text: &str) -> Result<Vec<String>, String> {
    let mut labels = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let Some((label, id)) = line.rsplit_once(' ') else {
            return Err(format!("词表第 {} 行缺少编号", i + 1));
        };
        if label.is_empty() || id.parse::<usize>() != Ok(i) {
            return Err(format!("词表第 {} 行应为非空词元和编号 {i}", i + 1));
        }
        labels.push(label.replace('▁', " "));
    }
    if labels.is_empty() {
        return Err("词表为空".into());
    }
    Ok(labels)
}

fn input(line: &str, size: usize) -> Result<(String, Vec<Frame>), String> {
    let (key, frames): (String, Vec<Frame>) =
        serde_json::from_str(line).map_err(|e| e.to_string())?;
    if key.trim().is_empty() || frames.is_empty() || frames.len() > u32::MAX as usize {
        return Err("语句编号或帧数无效".into());
    }
    validate(&frames, size)?;
    Ok((key, frames))
}

fn validate(frames: &[Frame], size: usize) -> Result<(), String> {
    for (i, frame) in frames.iter().enumerate() {
        if frame.first().is_none_or(|x| x.1 != 0.) || frame.windows(2).any(|x| x[0].1 < x[1].1) {
            return Err(format!("第 {} 帧需要从零开始降序排列的相对分数", i + 1));
        }
        for (j, &(token, score)) in frame.iter().enumerate() {
            if token as usize >= size
                || !score.is_finite()
                || frame[..j].iter().any(|x| x.0 == token)
            {
                return Err(format!("第 {} 帧词元或分数无效", i + 1));
            }
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let [flag, words, frames] = args.as_slice()
        && (flag == "--agree" || flag == "--align")
    {
        return joint::agree(words.as_ref(), frames.as_ref(), None, flag == "--align");
    }
    if let [flag, words, frames, learned] = args.as_slice()
        && flag == "--cascade"
    {
        return joint::agree(
            words.as_ref(),
            frames.as_ref(),
            Some(learned.as_ref()),
            true,
        );
    }
    if let [path, flag, english, drafts, train] = args.as_slice()
        && (flag == "--joint" || flag == "--dynamic" || flag == "--pool")
    {
        let labels = vocabulary(&std::fs::read_to_string(path)?)?;
        return joint::build(
            &labels,
            english.as_ref(),
            drafts.as_ref(),
            train.as_ref(),
            flag != "--joint",
            flag == "--pool",
        );
    }
    if let [path, flag] = args.as_slice()
        && flag == "--local"
    {
        return local::run(&vocabulary(&std::fs::read_to_string(path)?)?);
    }
    let [path] = args.as_slice() else {
        return Err("用法  acoustic tokens.txt [--local] < frames.ctc 或 acoustic [--agree|--align|--cascade] words.path frames.path [learned.path] < text.jsonl".into());
    };
    let labels = vocabulary(&std::fs::read_to_string(path)?)?;
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut time = vec![];
    for (i, line) in io::stdin().lock().lines().enumerate() {
        let (key, frames) =
            input(&line?, labels.len()).map_err(|e| format!("输入第 {} 行，{e}", i + 1))?;
        let timer = Instant::now();
        let raw = greedy(&labels, &frames);
        let lat = masses(&labels, &frames, BEAM);
        time.push(timer.elapsed().as_micros());
        serde_json::to_writer(&mut output, &(key, raw, lat))?;
        writeln!(output)?;
    }
    output.flush()?;
    timing(time);
    Ok(())
}

fn timing(mut time: Vec<u128>) {
    time.sort_unstable();
    if !time.is_empty() {
        eprintln!(
            "{} utterances P50 {} P95 {} P99 {} us",
            time.len(),
            time[time.len() / 2],
            time[time.len() * 95 / 100],
            time[time.len() * 99 / 100]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels() -> Vec<String> {
        vocabulary("<blank> 0\na 1\nA 2\n▁go! 3\nb 4").unwrap()
    }

    #[test]
    fn blank_separates_repeats() {
        let labels = labels();
        let frames = [1, 1, 0, 1].map(|t| vec![(t, 0.)]);
        assert_eq!(greedy(&labels, &frames), [("aa".into(), 0, 3)]);
        assert_eq!(masses(&labels, &frames, BEAM), [("aa".into(), 0, 3, 1.)]);
        let frames = [3, 3, 0, 3].map(|t| vec![(t, 0.)]);
        assert_eq!(
            masses(&labels, &frames, BEAM),
            [("go".into(), 0, 0, 1.), ("go".into(), 3, 3, 1.)]
        );
    }

    #[test]
    fn alternate_paths_add_mass_for_one_word_and_span() {
        let frames = [vec![(1, 0.), (2, 0.), (4, 0.)], vec![(0, 0.)]];
        assert_eq!(
            masses(&labels(), &frames, BEAM),
            [("a".into(), 0, 0, 0.666667), ("b".into(), 0, 0, 0.333333)]
        );
    }

    #[test]
    fn beam_keeps_the_strongest_paths_and_normalizes() {
        let frames = [vec![(1, 0.), (4, -1.)]];
        assert_eq!(masses(&labels(), &frames, 1), [("a".into(), 0, 0, 1.)]);
        assert_eq!(masses(&labels(), &frames, BEAM).len(), 2);
    }

    #[test]
    fn prunes_by_frame_score_and_beam_width() {
        let frames = [vec![(1, 0.), (4, -7.5)]];
        assert_eq!(masses(&labels(), &frames, BEAM), [("a".into(), 0, 0, 1.)]);
        let words: Vec<_> = (0..=BEAM + 1).map(|i| "a".repeat(i)).collect();
        let frame = (1..=BEAM + 1)
            .map(|i| (i as u32, -((i - 1) as f64) / 100.))
            .collect();
        let kept = masses(&words, &[frame], BEAM);
        assert_eq!(kept.len(), BEAM);
        assert!(kept.iter().all(|item| item.0.len() <= BEAM));
    }

    #[test]
    fn reject_invalid_vocabulary_and_frames() {
        for text in ["", "no-id", "a 1", "a 0\nb 0", " 0"] {
            assert!(vocabulary(text).is_err());
        }
        for line in [
            r#"["",[[[1,0]]]]"#,
            r#"["x",[]]"#,
            r#"["x",[[]]]"#,
            r#"["x",[[[5,0]]]]"#,
            r#"["x",[[[1,-1]]]]"#,
            r#"["x",[[[1,0],[1,-1]]]]"#,
            r#"["x",[[[1,0],[2,-3],[3,-1]]]]"#,
            r#"["x",[[[1,1e400]]]]"#,
            "bad",
        ] {
            assert!(input(line, 5).is_err(), "{line}");
        }
    }
}
