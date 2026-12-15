use super::{
    RATE, Segment,
    decode::{decode, padded},
    guard,
    overlap::PAD,
    punctuation, timeline,
};
use crate::convert::simplified;
use crate::text::{
    head, lexicon, rx as re, tail,
    terms::{self, custom, english, known, literal, near},
};
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerResult};
use similar::{Algorithm, DiffTag, capture_diff_slices, get_diff_ratio};

#[path = "consensus.rs"]
mod consensus;

const NUM: &str = "零〇一二三四五六七八九十百千万亿两幺";
const DOUBLE: &str = "爸妈爷奶姥叔姑姨哥姐弟妹宝娃家人各个次年月日常刚明白清楚确实真切仔细安静轻快慢渐远近高兴开心干净大小谢拜哈嘿呵嘻嗯啊好行等稍悄处看听想说讲试问读写走忙玩聊改笑转谈";

pub(super) fn strip(raw: &str) -> String {
    let cleaned = re!(r"<\|[^<>]*?(\|>|$)|(?i:[<\[](sil|noise|blank|unk|pad|s|/s)[>\]])")
        .replace_all(raw, "");
    let text = fancy!(r"(?<![A-Za-z0-9_])SIL(?![A-Za-z0-9_-])").replace_all(&cleaned, "");
    if text.chars().any(char::is_alphanumeric) {
        text.trim().to_owned()
    } else {
        String::new()
    }
}

pub(super) fn preview(text: &str, tokens: &[String], times: &[f32]) -> (String, bool) {
    let mut result = String::new();
    let mut echoes = 0;
    if tokens.len() == times.len() && strip(&tokens.concat()) == text {
        let han = |w: &str| re!(r"^\p{Han}$").is_match(w) && !NUM.contains(w);
        let mut i = 0;
        while i < tokens.len() {
            let word = &tokens[i];
            if i > 0
                && han(word)
                && word == &tokens[i - 1]
                && (0.0..=0.165).contains(&(times[i] - times[i - 1]))
            {
                let burst = i >= 2 && word == &tokens[i - 2];
                echoes += if burst { 2 } else { 1 };
                if burst || !DOUBLE.contains(word) {
                    i += 1;
                    continue;
                }
            } else if i >= 2
                && i + 1 < tokens.len()
                && han(word)
                && han(&tokens[i + 1])
                && tokens[i - 2..i] == tokens[i..i + 2]
            {
                let dt = (times[i] - times[i - 2]).max(times[i + 1] - times[i - 1]);
                if dt <= 0.33 {
                    echoes += 1;
                }
                if dt <= 0.165 {
                    i += 2;
                    continue;
                }
            }
            result.push_str(word);
            i += 1;
        }
    } else {
        result.push_str(text);
    }
    let result = strip(&result)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (
        fancy!(r"(?<=\p{Han}) +(?=\p{Han})")
            .replace_all(&result, "")
            .into_owned(),
        echoes >= 2,
    )
}

fn unknown(s: &str) -> bool {
    english()
        .find_iter(s)
        .any(|m| m.len() > 1 && known(m.as_str()).is_none())
}

pub fn uncertain_spelling(text: &str) -> bool {
    english().find_iter(text).any(|m| {
        let word = m.as_str();
        known(word).is_none() && !terms::established(&word.to_ascii_lowercase())
    })
}

fn skeleton(s: &str) -> String {
    english()
        .replace_all(s, "#")
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '#')
        .collect()
}

fn restored<'a>(words: &'a lexicon::Lexicon, a: &str, b: &str) -> Option<&'a str> {
    let name = words.canonical(b)?;
    let clipped = a.len() >= 3
        && a.len() < b.len()
        && b.len() - a.len() <= 2
        && (b.starts_with(a) || b.ends_with(a));
    (clipped
        || words.alias(a) == Some(name)
        || name.starts_with(char::is_uppercase) && near(a, name))
    .then_some(name)
}

fn corroborate<'a>(
    lexicon: &'a lexicon::Lexicon,
    text: &str,
    m: regex::Match<'_>,
    b: &str,
    local: &str,
) -> Option<&'a str> {
    let left = skeleton(&text[..m.start()]);
    let right = skeleton(&text[m.end()..]);
    let (l, r) = (tail(&left, 2), head(&right, 2));
    if l.chars().count() != 2
        || r.chars().count() != 2
        || skeleton(text).matches(&format!("{l}#{r}")).count() != 1
    {
        return None;
    }
    let a = m.as_str().to_ascii_lowercase();
    let witness = english().find_iter(local).find(|x| {
        skeleton(&local[..x.start()]).ends_with(l)
            && skeleton(&local[x.end()..]).starts_with(r)
            && !literal(local, *x)
    })?;
    let c = witness.as_str().to_ascii_lowercase();
    if [a.as_str(), b, c.as_str()]
        .iter()
        .any(|w| w.len() > 17 || !w.bytes().all(|v| v.is_ascii_alphabetic()))
    {
        return None;
    }
    let drops = |s: &str, target: &str| {
        s.len() == target.len() + 1
            && (1..s.len() - 1).any(|i| s[..i] == target[..i] && s[i + 1..] == target[i..])
    };
    let mut options = lexicon.vocabulary().filter(|term| {
        let term = term.to_ascii_lowercase();
        if a == b {
            c == term
                && (2..=3).any(|n| {
                    n < term.len()
                        && (1..term.len() - n)
                            .any(|i| a == format!("{}{}", &term[..i + n], &term[i..]))
                })
        } else if a.len() <= 4 && b.len() >= 5 && b.ends_with(&a) && c.ends_with(&a) && b != c {
            term.ends_with(&a) && (term == b || drops(&term, b)) && (term == c || drops(&c, &term))
        } else {
            a.len() >= 4
                && b.len() >= 4
                && (drops(&a, b) || drops(b, &a))
                && (term == c || drops(&c, &term))
                && term.starts_with(&a[..1])
                && term.ends_with(&a[a.len() - 2..])
        }
    });
    let word = options.next()?;
    options.next().is_none().then_some(word)
}

fn vocabulary(text: &str, other: &str, local: &str, reserved: &[&str]) -> String {
    let lexicon = lexicon::current();
    let text = if !other.is_empty() && text.contains(' ') && skeleton(text) != skeleton(other) {
        terms::resolve(text.to_owned(), reserved, "", "", false)
    } else {
        text.to_owned()
    };
    let mut words = english().find_iter(other);
    let aligned = !other.is_empty() && skeleton(&text) == skeleton(other);
    let result = english().replace_all(&text, |cap: &regex::Captures| {
        let m = cap.get(0).unwrap();
        let next = words.next();
        let word = m.as_str();
        if custom(word, reserved) || literal(&text, m) {
            return word.to_owned();
        }
        if let Some(name) = known(word) {
            return name.to_owned();
        }
        if lexicon.canonical(word).is_some() || terms::established(&word.to_ascii_lowercase()) {
            return word.to_owned();
        }
        if aligned
            && let Some(n) = next
            && !literal(other, n)
        {
            let b = n.as_str().to_ascii_lowercase();
            if let Some(name) = restored(&lexicon, &word.to_ascii_lowercase(), &b)
                .or_else(|| corroborate(&lexicon, &text, m, &b, local))
            {
                return name.to_owned();
            }
        }
        word.to_owned()
    });
    terms::spoken_aliases()
        .replace_all(&result, |cap: &regex::Captures| {
            let m = cap.get(0).unwrap();
            let overlaps = reserved.iter().any(|name| {
                result
                    .match_indices(name)
                    .any(|(i, _)| i < m.end() && i + name.len() > m.start())
            });
            if overlaps || literal(&result, m) {
                m.as_str().to_owned()
            } else if m.as_str().starts_with('乌') {
                "Ubuntu".to_owned()
            } else {
                "轻言输入法".to_owned()
            }
        })
        .into_owned()
}

impl Segment {
    pub(super) fn baseline(&self, prefs: &crate::config::Settings) -> String {
        crate::text::with_reserved(prefs, |reserved| {
            vocabulary(&self.prepared, &self.alternate, &self.local, reserved)
        })
    }

    pub(super) fn candidates(
        &mut self,
        prefs: &crate::config::Settings,
        nearby: &[&str],
    ) -> Vec<crate::text::rank::Decision> {
        crate::text::with_reserved(prefs, |reserved| {
            timeline::restore(&mut self.prepared, &self.timeline, reserved);
            self.prepared = vocabulary(&self.prepared, &self.alternate, &self.local, reserved);
            let readings = [
                self.alternate.as_str(),
                self.local.as_str(),
                self.live.as_str(),
            ];
            consensus::restore(&mut self.prepared, readings, reserved, nearby);
            lexicon::current().timed_decisions(&self.prepared, readings, reserved, |raw| {
                timeline::rivals(&self.timeline, raw)
            })
        })
    }

    pub(super) fn prepare(&mut self, prefs: &crate::config::Settings, nearby: &[&str]) {
        let choices = self.candidates(prefs, nearby);
        if let Some(model) = &lexicon::current().model {
            model.rewrite(&mut self.prepared, &choices);
        }
        self.timeline = Vec::new();
        self.alternate = String::new();
        self.local = String::new();
    }
}

pub(super) struct Heard {
    first: OfflineRecognizerResult,
    early: Option<OfflineRecognizerResult>,
}

pub(super) fn listen(model: &OfflineRecognizer, samples: &[f32], parallel: bool) -> Option<Heard> {
    let audio = padded(samples, RATE);
    std::thread::scope(|scope| {
        let job = if parallel {
            std::thread::Builder::new()
                .spawn_scoped(scope, || decode(model, &audio[RATE - PAD..]))
                .ok()
        } else {
            None
        };
        let first = decode(model, &audio)?;
        let early = job.and_then(|j| j.join().ok().flatten());
        Some(Heard { first, early })
    })
}

pub(super) fn correct(
    model: &OfflineRecognizer,
    samples: &[f32],
    smart: bool,
    live: &str,
    Heard { first, early }: Heard,
    clip: super::overlap::Clip,
) -> Option<Segment> {
    let alternate = |audio: &[f32]| decode(model, &padded(audio, PAD));
    let crop = |audio: &[f32]| alternate(audio).map(|r| r.text).unwrap_or_default();
    let mixed = live.bytes().any(|b| b.is_ascii_alphabetic());
    let raw = first.text;
    if raw.is_empty() {
        return None;
    }
    if !smart {
        return Some(Segment {
            raw,
            ..Segment::default()
        });
    }
    let times = first.timestamps.as_deref().unwrap_or(&[]);
    let mut draft = punctuation::pauses(&raw, &first.tokens, times);
    let ambiguous = re!(r"(^|[，。！？；])(千万|一定|可|请|也|先)被\p{Han}{3}").is_match(&raw);
    let needs_vote = unknown(&raw) || ambiguous;
    let review = ambiguous || needs_vote && uncertain_spelling(&raw);
    let timing = mixed
        && !english()
            .find_iter(live)
            .map(|m| m.as_str().to_ascii_lowercase())
            .eq(english()
                .find_iter(&raw)
                .map(|m| m.as_str().to_ascii_lowercase()));
    let mut timeline = Vec::new();
    let mut second = String::new();
    let mut local = String::new();
    if (review || timing)
        && let Some(other) = early.or_else(|| alternate(samples))
    {
        if mixed
            && let Some(main) = timeline::Track::new(&first.tokens, times, -1.)
            && let Some(alt) = timeline::Track::new(
                &other.tokens,
                other.timestamps.as_deref().unwrap_or(&[]),
                -(PAD as f32 / RATE as f32),
            )
        {
            timeline = vec![main, alt];
        }
        if needs_vote {
            second = other.text;
        }
    }
    if review && first.tokens.len() == times.len() && first.tokens.concat() == raw {
        if ambiguous && !raw.contains('了') && raw.replacen('被', "别", 1) == second {
            let tail = 2 * RATE / 5;
            let mean = |s: &[f32]| s.iter().map(|f| f.abs()).sum::<f32>() / s.len() as f32;
            if samples.len() > tail
                && times
                    .last()
                    .is_some_and(|t| samples.len() as f32 / RATE as f32 - (t - 1.) >= 0.8)
                && 2. * mean(&samples[samples.len() - tail..]) < mean(samples)
                && crop(&samples[..samples.len() - tail]) == second
            {
                draft = second.clone();
            }
        }
        if skeleton(&raw) == skeleton(&second) {
            for (a, b) in english().find_iter(&raw).zip(english().find_iter(&second)) {
                if literal(&raw, a)
                    || known(a.as_str()).is_some()
                    || restored(
                        &lexicon::current(),
                        &a.as_str().to_ascii_lowercase(),
                        &b.as_str().to_ascii_lowercase(),
                    )
                    .is_some()
                {
                    continue;
                }
                if a.len() < 2 || b.len() < 4 || a.len() > 16 || b.len() > 16 {
                    continue;
                }
                let mut offset = 0;
                if let Some(i) = first.tokens.iter().position(|w| {
                    offset += w.len();
                    offset > a.start()
                }) {
                    let center = ((times[i] - 1.) * RATE as f32) as usize;
                    if center <= samples.len() {
                        local = clip.read(center, samples, &second, crop);
                        break;
                    }
                }
            }
        }
    }
    Some(Segment {
        raw,
        prepared: draft,
        alternate: second,
        local,
        timeline,
        ..Segment::default()
    })
}

fn compact(s: &str) -> Vec<char> {
    s.to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub(super) fn needs_review(fast: &str, live: &str) -> bool {
    let (a, b) = (compact(fast), compact(live));
    let special = re!(r"不|没|别|\d+");
    !a.is_empty()
        && (unknown(fast)
            || special
                .find_iter(fast)
                .map(|m| m.as_str())
                .ne(special.find_iter(live).map(|m| m.as_str()))
            || a != b
                && get_diff_ratio(
                    &capture_diff_slices(Algorithm::Myers, &a, &b),
                    a.len(),
                    b.len(),
                ) < 0.91)
}

fn clock(s: &str) -> String {
    re!(r"(早上|上午|中午|下午|晚上|凌晨|今晚|明早)([零一二两三四五六七八九十]{1,3})点")
        .replace_all(s, |c: &regex::Captures| {
            let hour = c[2].replace('两', "二");
            let digit = |v: &str| {
                "零一二三四五六七八九"
                    .chars()
                    .position(|d| v.starts_with(d))
            };
            let n = match hour.split_once('十') {
                Some((h, t)) => digit(h).unwrap_or(1) * 10 + digit(t).unwrap_or(0),
                None => digit(&hour).unwrap_or(99),
            };
            if n <= 24 {
                format!("{}{n}点", &c[1])
            } else {
                c[0].to_owned()
            }
        })
        .into_owned()
}

pub(super) fn choose(fast: &str, live: &str, second: &str, reserved: &[&str]) -> Option<String> {
    let second = clock(simplified(second).as_deref().unwrap_or(second));
    if second.contains('\n') || fancy!(r"(.{2,12})\1{3,}").is_match(&second).unwrap_or(true) {
        return None;
    }
    let second = terms::resolve(
        vocabulary(&second, "", "", reserved),
        reserved,
        "",
        "",
        false,
    );
    let mut supported = vocabulary(fast, &second, live, reserved);
    consensus::restore(&mut supported, [&second, "", live], reserved, &[]);
    if !guard::protected(&supported, &second)
        || reserved
            .iter()
            .any(|name| supported.matches(name).count() != second.matches(name).count())
        || terms::spoken_aliases().find_iter(&supported).any(|m| {
            literal(&supported, m)
                && supported.matches(m.as_str()).count() != second.matches(m.as_str()).count()
        })
    {
        return None;
    }
    let (a, b) = (compact(&supported), compact(&second));
    if b.is_empty() || b.len() * 100 < 65 * a.len() || b.len() * 10 > a.len() * 14 + 20 {
        return None;
    }
    let changes = capture_diff_slices(Algorithm::Myers, &a, &b);
    if get_diff_ratio(&changes, a.len(), b.len()) < 0.78 {
        return None;
    }
    let witness = compact(live);
    for change in changes {
        let (tag, x, y) = change.as_tag_tuple();
        if tag == DiffTag::Equal {
            continue;
        }
        if x.len().max(y.len()) > 7 {
            return None;
        }
        let phrase = &a[x.start.saturating_sub(2)..(x.end + 2).min(a.len())];
        if phrase.len() >= 3
            && witness.windows(phrase.len()).any(|w| w == phrase)
            && !b.windows(phrase.len()).any(|w| w == phrase)
        {
            return None;
        }
    }
    Some(second)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocabulary(text: &str, other: &str, local: &str) -> String {
        super::vocabulary(text, other, local, &[])
    }
    fn choose(fast: &str, live: &str, second: &str) -> Option<String> {
        super::choose(fast, live, second, &[])
    }

    #[test]
    fn ordinary_words_do_not_mask_unresolved_names() {
        assert!(!uncertain_spelling("打开 GitHub 和 Ubuntu"));
        if terms::established("office") && terms::established("building") {
            assert!(!uncertain_spelling("office building 旁边"));
        }
        assert!(uncertain_spelling("在 office 里打开 ktHub"));
        assert!(uncertain_spelling("用 ws 更新 Ubuntu"));
    }

    #[test]
    fn echoes_and_numbers() {
        for (raw, shown) in [
            ("打打开门门门", "打开门"),
            ("打开打开打开", "打开"),
            ("看看妈妈", "看看妈妈"),
            ("一一对应，电话10000。", "一一对应，电话10000。"),
        ] {
            let tokens: Vec<_> = raw.chars().map(|c| c.to_string()).collect();
            let times: Vec<_> = (0..tokens.len()).map(|n| n as f32 * 0.04).collect();
            assert_eq!(preview(raw, &tokens, &times).0, shown);
        }
    }

    #[test]
    fn keep_paths_and_require_acoustic_agreement() {
        assert_eq!(vocabulary("打开轻颜输入法。", "", ""), "打开轻言输入法。");
        assert_eq!(
            vocabulary("使用thon开发。", "使用python开发。", ""),
            "使用Python开发。"
        );
        assert_eq!(
            vocabulary("使用thon开发。", "学python编程。", ""),
            "使用thon开发。"
        );
        assert_eq!(
            vocabulary("路径/opt/linux/bin", "", ""),
            "路径/opt/linux/bin"
        );
        assert_eq!(
            vocabulary(
                "改用payon编译。",
                "改用paon编译。",
                "想改用paython编译这个库。"
            ),
            "改用Python编译。"
        );
        assert_eq!(
            vocabulary("尝试ws系统。", "尝试Windws系统。", "尝试Windoaws系统。"),
            "尝试Windows系统。"
        );
        assert_eq!(
            vocabulary("更新get upub的分支。", "更新gitthub的分支。", ""),
            "更新GitHub的分支。"
        );
    }

    #[test]
    fn literal_and_personal_names_survive_both_passes() {
        for s in ["路径/乌班图/账户", "仓库名为青岩输入法", "保留“乌班图”"]
        {
            assert_eq!(vocabulary(s, "", ""), s);
        }
        for (s, name) in [
            ("请使用青岩输入法", "青岩"),
            ("请使用乌班图", "乌班图"),
            ("试试新青年输入法", "新青年"),
        ] {
            assert_eq!(super::vocabulary(s, "", "", &[name]), s);
        }
        assert_eq!(vocabulary("请使用乌班图。", "", ""), "请使用Ubuntu。");
        let s = "今天试试青岩输入法。";
        assert!(super::choose(s, "", "今天试试轻言输入法。", &["青岩"]).is_none());
        assert!(choose("保存到/青岩输入法", "", "保存到/轻言输入法").is_none());
        for (s, left, right) in [
            ("青岩输入法", "项目名是", ""),
            ("乌班图", "/opt/", ""),
            ("青岩输入法", "", "/目录"),
            ("ktHub", "我的 ID 是 ", " 仓库"),
            ("ktHub", "打开", " 项目名"),
        ] {
            assert!(terms::protected_edge(s, left, right));
        }
        assert!(!terms::protected_edge("ktHub", "提交到 ", " 仓库"));
    }

    #[test]
    fn names_before_guard() {
        let prose = "Please sketch an edge.";
        assert_eq!(vocabulary(prose, prose, ""), prose);
        assert_eq!(
            vocabulary("打开MongDB。", "打开MongoDB。", ""),
            "打开MongoDB。"
        );
        let a = "请别推送到ktHub的分支，版本是2.1。";
        let b = "请别推送到github的分支，版本是2.1。";
        assert_eq!(choose(a, "", b).unwrap(), b.replace("github", "GitHub"));
        assert!(super::choose(a, "", b, &["KTHub"]).is_none());
        for bad in [
            b.replace("2.1", "2.2"),
            b.replace("别", ""),
            b.replace("github", "GitLab"),
        ] {
            assert!(choose(a, "", &bad).is_none());
        }
        assert_eq!(
            vocabulary("使用ktLab。", "使用GitLab。", ""),
            "使用GitLab。"
        );
        assert_eq!(
            vocabulary("变量名为ktHub。", "变量名为GitHub。", ""),
            "变量名为ktHub。"
        );
    }

    #[test]
    fn second_opinion() {
        let fast = "开放时间早上9点至下午5点。";
        let live = "开放时间早上九点至于下下午五点";
        assert!(choose(fast, live, &fast.replace('放', "饭")).is_none());
        assert!(choose(fast, live, &fast.replace('9', "8")).is_none());
        assert_eq!(
            choose(fast, live, &live.replace("至于下", "至")).unwrap(),
            fast.trim_end_matches('。')
        );
    }

    #[test]
    fn corroborated_english_does_not_override_protected_details() {
        let first = "周四不要发送关于 develment 的报告。";
        let corrected = first.replace("develment", "development");
        assert_eq!(choose(first, "", &corrected).as_ref(), Some(&corrected));
        for other in [
            corrected.replace("不要", ""),
            corrected.replace("周四", "周五"),
            corrected.replace("development", "deployment"),
        ] {
            assert!(choose(first, "", &other).is_none());
        }
        assert!(super::choose(first, "", &corrected, &["develment"]).is_none());
    }
}
