use super::{
    fit::{self, Sample},
    packed::Words,
    student::{MAX, Row, State, Stats, Student},
};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::Path,
    sync::Arc,
    time::Instant,
};

type Site = Vec<(char, Row)>;

// Best complete path through each character, with the supplied syllable boundaries.
fn lattice(dict: &Words, sounds: &[&str]) -> Vec<HashMap<char, f32>> {
    let n = sounds.len();
    let mut left = vec![f32::NEG_INFINITY; n + 1];
    let mut right = left.clone();
    left[0] = 0.;
    right[n] = 0.;
    let mut edges = Vec::new();
    for i in 0..n {
        for j in i..n.min(i + 4) {
            if let Some(words) = dict.get(&sounds[i..=j]) {
                let best = words[0].score as f32;
                left[j + 1] = left[j + 1].max(left[i] + best);
                edges.push((i, j + 1, words));
            }
        }
    }
    let mut options = vec![HashMap::<char, f32>::new(); n];
    for (i, end, words) in edges.into_iter().rev() {
        right[i] = right[i].max(right[end] + words[0].score as f32);
        for word in words {
            let path = left[i] + word.score as f32 + right[end];
            if !path.is_finite() {
                continue;
            }
            for (p, ch) in (i..end).zip(word.chars()) {
                options[p]
                    .entry(ch)
                    .and_modify(|v| *v = v.max(path))
                    .or_insert(path);
            }
        }
    }
    options
}

pub(super) fn features(
    dict: &Words,
    stats: &Stats,
    sound: &str,
    raw: &str,
) -> io::Result<Vec<Site>> {
    let syllables: Vec<_> = sound.split_whitespace().collect();
    let n = syllables.len();
    let words: Vec<Vec<_>> = raw.split('|').map(|w| w.chars().collect()).collect();
    if !(4..=MAX).contains(&n)
        || syllables
            .iter()
            .any(|s| s.len() > 6 || !s.bytes().all(|c| c.is_ascii_lowercase()))
        || words.len() > 8
        || words
            .iter()
            .any(|w| w.len() != n || !w.iter().all(|c| ('一'..='鿿').contains(c)))
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let first = &words[0];
    let mut sites = Vec::with_capacity(n);
    for (i, paths) in lattice(dict, &syllables).into_iter().enumerate() {
        let mut ordered: Vec<_> = paths.keys().copied().collect();
        ordered.sort_unstable_by(|a, b| paths[b].total_cmp(&paths[a]).then(a.cmp(b)));
        let high = ordered.first().map_or(0., |c| paths[c]);
        let mut alphabet = vec![first[i]];
        for c in words
            .iter()
            .skip(1)
            .map(|w| w[i])
            .chain(ordered.into_iter().take(5))
        {
            if paths.contains_key(&c) && !alphabet.contains(&c) {
                alphabet.push(c);
            }
            if alphabet.len() == 8 {
                break;
            }
        }
        let mut site = Site::new();
        let left = i.checked_sub(1).map_or('\0', |j| first[j]);
        let right = first.get(i + 1).copied().unwrap_or('\0');
        for c in alphabet {
            let gap = paths.get(&c).map_or(16., |&v| (high - v).min(16.));
            let log = |x| (x as f32).ln_1p() * 0.1;
            let [f, x] = stats.counts(c, '^').map(log);
            let [g, y] = stats.counts(left, c).map(log);
            let [h, z] = stats.counts(c, right).map(log);
            let rank = words.iter().position(|w| w[i] == c);
            let support = words.iter().filter(|w| w[i] == c).count() as f32 / words.len() as f32;
            site.push((
                c,
                [
                    1.,
                    f32::from(c == first[i]),
                    support,
                    rank.map_or(0., |r| 1. / (r + 1) as f32),
                    f32::from(gap < 0.001),
                    -gap * 0.1,
                    f,
                    g,
                    h,
                    x,
                    y,
                    z,
                    f32::from(i == 0),
                    f32::from(i + 1 == n),
                    i as f32 / n as f32,
                    f32::from("的了着在是吗吧呢啊过到得地和我你他不没".contains(c)),
                ],
            ));
        }
        sites.push(site);
    }
    Ok(sites)
}

fn context(sites: &[Site]) -> Arc<[Row]> {
    sites.iter().map(|s| s[0].1).collect()
}

type Example<'a> = (&'a str, &'a str, &'a str, bool);

pub(super) fn examples(data: &str) -> io::Result<Vec<Example<'_>>> {
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in data.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [gold, syllables, id, raw] = fields[..] else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if !seen.insert(gold)
            || id.is_empty()
            || !(4..=MAX).contains(&gold.chars().count())
            || !gold.chars().all(|c| ('一'..='鿿').contains(&c))
            || gold.chars().count() != syllables.split_whitespace().count()
        {
            return Err(io::Error::other("重复原句或字音未对齐"));
        }
        rows.push((gold, syllables, raw, !id.ends_with('0')));
    }
    Ok(rows)
}

pub fn train(data: &str, dir: &Path, out: &Path) -> io::Result<()> {
    let rows = examples(data)?;
    let dict = Words::open(dir)?;
    let mut stats = fit::frequencies(dir)?;
    for &(gold, _, _, learn) in &rows {
        if learn {
            fit::update(&mut stats, gold, true);
        }
    }
    let (mut train, mut valid) = (Vec::new(), Vec::new());
    for (gold, sound, words, learn) in rows {
        // Remove every occurrence, including repeated characters and pairs.
        if learn {
            fit::update(&mut stats, gold, false);
        }
        let sites = features(&dict, &stats, sound, words)?;
        if learn {
            fit::update(&mut stats, gold, true);
        }
        let ctx = context(&sites);
        for (site, c) in sites.into_iter().zip(gold.chars()) {
            if site.len() < 2 {
                continue;
            }
            let Some(target) = site.iter().position(|item| item.0 == c) else {
                continue;
            };
            let answers = site.into_iter().map(|(_, x)| vec![x]).collect();
            let sample = Sample {
                answers,
                target,
                teacher: None,
                context: Some(ctx.clone()),
            };
            if learn {
                train.push(sample);
            } else {
                valid.push(sample);
            }
        }
    }
    drop(dict);
    fs::create_dir(out)?;
    fit::optimize(train, valid, stats, out, 0., "char")
}

type Scores = Vec<(char, f32)>;

pub(super) fn score(net: &Student, sites: &[Site]) -> Vec<Scores> {
    let ctx = context(sites);
    let mut state = State::default();
    sites
        .iter()
        .map(|site| {
            let mut scores: Scores = site
                .iter()
                .map(|(c, x)| (*c, net.block.cross(&[*x], &ctx, &mut state)))
                .collect();
            scores.sort_by(|a, b| b.1.total_cmp(&a.1));
            scores
        })
        .collect()
}

fn emit(scores: &[Scores]) -> Vec<String> {
    let mut paths = vec![(String::new(), 0.)];
    for choices in scores {
        let mut next = Vec::new();
        for (head, base) in paths {
            for &(ch, score) in choices {
                let mut prefix = head.clone();
                prefix.push(ch);
                next.push((prefix, base + score));
            }
        }
        next.sort_by(|a, b| b.1.total_cmp(&a.1));
        next.truncate(5);
        paths = next;
    }
    paths.into_iter().map(|x| x.0).collect()
}

fn fuse(
    net: &Student,
    sound: &str,
    raw: &str,
    scores: &[Scores],
    choices: &mut Vec<String>,
) -> f32 {
    let syllables: Vec<_> = sound.split_whitespace().collect();
    let prior: Vec<_> = raw.split('|').collect();
    let mut state = State::default();
    let mut all = Vec::new();
    for word in prior
        .iter()
        .copied()
        .chain(choices.iter().map(String::as_str))
    {
        if all.iter().any(|&(candidate, _, _)| candidate == word) {
            continue;
        }
        let Some(x) = net.stats.features(word, &syllables, 0) else {
            continue;
        };
        let Some(local) = word
            .chars()
            .zip(scores)
            .map(|(c, site)| site.iter().find(|p| p.0 == c).map(|p| p.1 - site[0].1))
            .sum::<Option<f32>>()
        else {
            continue;
        };
        let rank = prior.iter().position(|&w| w == word).unwrap_or(prior.len());
        let language = net.block.score(&x, &mut state) - 1.6 * (1. + rank as f32).ln();
        all.push((word, language + local, language));
    }
    if all.len() < 2 {
        return 0.;
    }
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    // A promotion needs agreement from both decoders independently.
    let strength = if all[0].0 == choices[0] {
        all[0].2
            - all[1..]
                .iter()
                .map(|x| x.2)
                .fold(f32::NEG_INFINITY, f32::max)
    } else {
        0.
    };
    *choices = all
        .into_iter()
        .take(5)
        .map(|(w, _, _)| w.to_owned())
        .collect();
    strength.max(0.)
}

pub fn calibrate(data: &str, predictions: &str) -> io::Result<f32> {
    let mut lines = predictions.lines();
    let mut seen = std::collections::HashSet::new();
    let mut floor = 0f32;
    for row in data.lines() {
        let input: Vec<_> = row.split('\t').collect();
        let output: Vec<_> = lines.next().unwrap_or_default().split('\t').collect();
        let (&[gold, _, id, raw], &[_, gap, choices]) = (input.as_slice(), output.as_slice())
        else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        let first = raw.split('|').next().unwrap();
        let proposed = choices.split('|').next().unwrap();
        let gap = gap.parse::<f32>().map_err(io::Error::other)?;
        if !seen.insert(gold)
            || !id.ends_with('0')
            || !gap.is_finite()
            || gap < 0.
            || gold.is_empty()
            || [first, proposed]
                .iter()
                .any(|s| s.chars().count() != gold.chars().count())
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if super::harms(gold, first, proposed) {
            floor = floor.max(gap);
        }
    }
    if seen.is_empty() || lines.next().is_some() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(floor)
}

fn protect(raw: &str, gap: f32, floor: f32, choices: &mut Vec<String>) {
    if !gap.is_finite() || gap <= floor {
        choices.clear();
        choices.extend(raw.split('|').take(5).map(str::to_owned));
    }
}

pub fn predict(
    dir: &Path,
    model: &Path,
    rerank: Option<&Path>,
    floor: Option<f32>,
) -> io::Result<()> {
    if floor.is_some_and(|f| !f.is_finite() || f < 0.) {
        return Err(io::Error::other("分差下限必须为非负有限数"));
    }
    let net = Student::open(model)?;
    let rerank = rerank.map(Student::open).transpose()?;
    let dict = Words::open(dir)?;
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lines() {
        let line = line?;
        let (sound, raw) = line.split_once('\t').ok_or(io::ErrorKind::InvalidData)?;
        let start = Instant::now();
        let sites = features(&dict, &net.stats, sound, raw)?;
        let scores = score(&net, &sites);
        let mut gap = scores
            .iter()
            .zip(&sites)
            .filter(|(s, x)| s[0].0 != x[0].0)
            .map(|(s, _)| s[0].1 - s[1].1)
            .fold(f32::INFINITY, f32::min);
        let mut choices = emit(&scores);
        if let Some(net) = &rerank {
            gap = gap.min(fuse(net, sound, raw, &scores, &mut choices));
        }
        if choices[0] == raw.split('|').next().unwrap() {
            gap = 0.;
        }
        if let Some(f) = floor {
            protect(raw, gap, f, &mut choices);
        }
        writeln!(
            output,
            "{}\t{gap}\t{}",
            start.elapsed().as_nanos(),
            choices.join("|")
        )?;
    }
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_rejects_training_or_unmatched_rows() {
        let test = "晚安\twan an\t100\t晚安|晚按";
        let result = "180\t2.4\t晚按|晚安";
        assert_eq!(calibrate(test, result).unwrap(), 2.4);
        assert!(calibrate(&test.replace("100", "101"), result).is_err());
        assert!(calibrate(test, "").is_err());
        assert!(calibrate(test, &result.replace("2.4", "NaN")).is_err());
    }

    #[test]
    fn equality_abstains_and_keeps_the_original_page() {
        for gap in [0., 2., f32::NAN] {
            let mut output = vec!["新句".to_string()];
            protect("原句|圆锯", gap, 2., &mut output);
            assert_eq!(output, ["原句", "圆锯"]);
        }
        let mut output = vec!["新句".to_string()];
        protect("原句|圆锯", 2.1, 2., &mut output);
        assert_eq!(output, ["新句"]);
    }

    #[test]
    fn examples_cannot_cross_the_holdout_boundary() {
        let held = "带我回家\tdai wo hui jia\t10\t带我回家";
        let train = held.replace("10", "11");
        assert!(!examples(held).unwrap()[0].3);
        assert!(examples(&format!("{train}\n{held}")).is_err());
        assert!(examples(&held.replace('带', "㐀")).is_err());
        assert!(examples(&held.replace("dai ", "")).is_err());
    }

    #[test]
    fn a_new_character_requires_a_complete_path() {
        let dict = Words::read([
            "西\txī\t20\n安\tān\t17\n先\txiān\t14\n希\txī\t3".as_bytes(),
            "西安\txī ān\t900".as_bytes(),
        ])
        .unwrap();
        let p = lattice(&dict, &["xi", "an"]);
        assert!(p[0][&'西'] > p[0][&'希']);
        assert!(!p[0].contains_key(&'先'));
        assert!(lattice(&dict, &["xi", "zz"]).iter().all(HashMap::is_empty));
        let stats = Stats::default();
        let x = features(&dict, &stats, "xi an xi an", "希安希安|先安先安").unwrap();
        assert!(x[0].iter().any(|x| x.0 == '西'));
        assert!(!x[0].iter().any(|x| x.0 == '先'));
        assert!(features(&dict, &stats, "xi an", "西安西安").is_err());
    }

    #[test]
    fn emission_combines_independent_positions() {
        let mut scores = vec![
            vec![('名', 3.), ('民', 2.)],
            vec![('歌', 2.), ('哥', 1.)],
            vec![('会', 2.), ('汇', 1.)],
        ];
        let ranked = emit(&scores);
        assert_eq!(ranked.len(), 5);
        assert_eq!(ranked[0], "名歌会");
        scores[0].swap(0, 1);
        assert_eq!(emit(&scores)[0], "名歌会");
        assert!(ranked.contains(&"民歌会".to_string()));
    }

    #[test]
    fn held_out_sentence_leaves_no_self_counts() {
        let mut s = Stats::default();
        fit::update(&mut s, "小小心愿", true);
        fit::update(&mut s, "小小小心", true);
        fit::update(&mut s, "小小小心", false);
        assert_eq!(s.counts('小', '^')[1], 2);
        assert_eq!(s.counts('小', '小')[1], 1);
        assert_eq!(s.counts('心', '\0')[1], 0);
    }
}
