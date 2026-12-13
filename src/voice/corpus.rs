use super::{Message, join, repair};
use crate::{
    config::Settings,
    text::{
        self,
        rank::{Decision, Model},
    },
};
use std::io::{self, BufRead};

#[derive(Default, Clone)]
pub struct Sample {
    pub raw: String,
    baseline: String,
    pub draft: String,
    pub decisions: Vec<Decision>,
}

impl Sample {
    pub fn read(input: &mut impl BufRead, prefs: &Settings) -> io::Result<Self> {
        let mut sample = Self::default();
        let mut forced = false;
        for line in input.lines() {
            match Message::parse(line?.as_bytes())? {
                Message::Segment { mut part, .. } => {
                    for draft in [&mut sample.baseline, &mut sample.draft] {
                        if forced && draft.ends_with('。') {
                            draft.pop();
                        }
                    }
                    forced = part.forced;
                    let mut baseline = |s: &str| {
                        sample.baseline = join(std::mem::take(&mut sample.baseline), s);
                    };
                    let alternatives =
                        if text::terms::protected_edge(&part.prepared, &sample.draft, "") {
                            baseline(&part.prepared);
                            vec![]
                        } else {
                            let nearby = [text::tail(&sample.draft, 160)];
                            part.candidates(
                                prefs,
                                if prefs.use_context { &nearby } else { &[] },
                                baseline,
                            )
                        };
                    sample.raw = join(sample.raw, &part.raw);
                    sample.draft = join(sample.draft, &part.prepared);
                    let offset = sample.draft.len() - part.prepared.len();
                    for mut d in alternatives {
                        d.range.start += offset;
                        d.range.end += offset;
                        sample.decisions.push(d);
                    }
                }
                Message::Done(..) => return Ok(sample),
                _ => {}
            }
        }
        Err(io::Error::other("识别结果不完整"))
    }

    pub fn result(&self, model: Option<&Model>, prefs: &Settings) -> String {
        let Some(m) = model else {
            return Self::finish(&self.baseline, prefs);
        };
        let mut draft = self.draft.clone();
        m.rewrite(&mut draft, &self.decisions);
        Self::finish(&draft, prefs)
    }

    pub fn finish(draft: &str, prefs: &Settings) -> String {
        text::smart(&repair(draft), prefs, "", "")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Segment;

    #[test]
    fn a_reused_short_clip_only_votes_once() {
        let original = "开始 dital transformation";
        let alternative = "开始 digital transformation";
        let run = |live: &str| {
            let part = Segment {
                raw: original.into(),
                prepared: original.into(),
                alternate: alternative.into(),
                local: alternative.into(),
                live: live.into(),
                ..Segment::default()
            };
            let mut buffer = serde_json::to_vec(&Message::Segment { end: 32_000, part }).unwrap();
            buffer.push(b'\n');
            serde_json::to_writer(&mut buffer, &Message::Done(false, vec![])).unwrap();
            Sample::read(&mut buffer.as_slice(), &Settings::default()).unwrap()
        };
        let single = run("");
        assert_eq!(single.draft, original);
        assert!(
            single
                .decisions
                .iter()
                .flat_map(|d| &d.options)
                .all(|item| { item.features[9] == 0. && item.features[12] == 0. })
        );
        assert_eq!(run(alternative).draft, alternative);
    }

    #[test]
    fn literals_survive_multiple_boundaries() {
        let segment = |s: &str| Segment {
            prepared: s.into(),
            forced: true,
            ..Default::default()
        };
        for parts in [["我的密码。", "是"], ["“", "前半句"], ["请打开。", "/tmp/"]] {
            assert!(segment("comit").protected(&parts.map(segment), "", ""));
        }
    }

    #[test]
    fn protect_split_literals() {
        for prefix in ["我的密码是", "请打开 /tmp/", "账号是", "变量", "“"] {
            for forced in [true, false] {
                let first = Segment {
                    prepared: format!("{prefix}{}", if forced { "。" } else { "" }),
                    forced,
                    ..Default::default()
                };
                let second = Segment {
                    prepared: "comit code".into(),
                    alternate: "commit code".into(),
                    ..Default::default()
                };
                assert!(second.protected(std::slice::from_ref(&first), "", ""));
                let mut buffer = vec![];
                for item in [
                    Message::Segment {
                        end: 1,
                        part: first,
                    },
                    Message::Segment {
                        end: 2,
                        part: second,
                    },
                    Message::Done(false, vec![]),
                ] {
                    serde_json::to_writer(&mut buffer, &item).unwrap();
                    buffer.push(b'\n');
                }
                let prefs = Settings::default();
                let s = Sample::read(&mut buffer.as_slice(), &prefs).unwrap();
                assert!(s.decisions.is_empty());
                assert!(s.result(None, &prefs).contains("comit code"));
            }
        }
    }
}
