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
            match serde_json::from_str(&line?)? {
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
                            part.candidates(prefs, baseline)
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
