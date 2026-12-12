use serde_json::{Value, json};

pub const READINGS: &[(&str, &str, &str)] = &[
    (
        "中英与时间",
        "我在 Ubuntu 上测试轻言输入法。明天下午3点开会，不是上午。请把 Python 的测试报告发给我。",
        "读到「轻言」时稍作停顿。",
    ),
    (
        "换词与否定",
        "周五上午10点，我们一起看一下 GitHub 上的项目。请先备份文件，不要删除旧版本。还有，会议改到下午2点，地点不变。",
        "在「备份」和「文件」之间停一下。",
    ),
    (
        "长文与分段",
        concat!(
            "今天下班回家的路上，我突然想到一个问题。如果每说一句话都要盯着屏幕改字，那我为什么不直接打字呢？",
            "我希望自己能放松一点，想到什么就说什么。哪怕中间停下来想一想，输入法也能接着听，把前后的意思连起来。\n\n",
            "另外，我经常一边看文档，一边说出自己的想法。比如，这周我们打算在 Linux 上试用新版软件，先请两位同事体验，",
            "下周再决定要不要推广。这里的重点是先试用，还没有决定正式上线。\n\n",
            "最后，请把刚才的内容整理成几段自然的话，保留我的疑问，也别漏掉最后这句话。"
        ),
        "不用念标点，换段时歇一会儿。",
    ),
    (
        "口头语与重复",
        "嗯，我想，我想问一下，明天下午有时间吗？呃，如果方便的话，咱们一起看看那个文件。然后的话，我希望你先把意见发给我，不用急着改。",
        "照稿念出「嗯」「呃」，看看整理后的效果。",
    ),
    ("自由口述", "", "随意说一段话，结束后对照两份稿子。"),
];
const CLEAN: &str = "我想问一下，明天下午有时间吗？如果方便的话，咱们一起看看那个文件。我希望你先把意见发给我，不用急着改。";

fn syllables(s: &str) -> Vec<(char, String)> {
    let mut letters = Vec::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            letters.push((c, String::new()));
        } else if let Some((_, marks)) = letters.last_mut() {
            let c = match c {
                ',' => '，',
                '!' => '！',
                '?' => '？',
                ';' => '；',
                ':' => '：',
                c => c,
            };
            if "，。！？；：、".contains(c) {
                marks.push(c);
            }
        }
    }
    letters
}

fn score(reference: &str, text: &str) -> (Value, Value, f64, Vec<[String; 2]>) {
    let (a, b) = (syllables(reference), syllables(text));
    let (mut i, mut j) = (a.len(), b.len());
    let mut cost = vec![(0..=j).collect::<Vec<_>>()];
    for (x, (old, _)) in a.iter().enumerate() {
        let mut row = vec![x + 1];
        for (y, (new, _)) in b.iter().enumerate() {
            row.push((cost[x][y] + usize::from(old != new)).min(1 + cost[x][y + 1].min(row[y])));
        }
        cost.push(row);
    }
    let errors = cost[i][j];
    let mut matched = 0;
    let mut edits = Vec::new();
    let mut start = (i, j);
    loop {
        let equal = i > 0 && j > 0 && a[i - 1].0 == b[j - 1].0;
        if equal || (i == 0 && j == 0) {
            if start != (i, j) {
                edits.push([
                    a[i..start.0].iter().map(|x| x.0).collect::<String>(),
                    b[j..start.1].iter().map(|x| x.0).collect(),
                ]);
            }
            if !equal {
                break;
            }
            i -= 1;
            j -= 1;
            start = (i, j);
            let mut marks = a[i].1.clone();
            for mark in b[j].1.chars() {
                if let Some(pos) = marks.find(mark) {
                    marks.remove(pos);
                    matched += 1;
                }
            }
        } else if i > 0 && cost[i - 1][j] + 1 == cost[i][j] {
            i -= 1;
        } else if j > 0 && cost[i][j - 1] + 1 == cost[i][j] {
            j -= 1;
        } else {
            i -= 1;
            j -= 1;
        }
    }
    edits.reverse();
    let cer = errors as f64 / a.len().max(1) as f64;
    let marks = |s: &[(char, String)]| s.iter().map(|x| x.1.chars().count()).sum::<usize>();
    let counts = json!({"chars":a.len(),"errors":errors,"expected":marks(&a),"proposed":marks(&b),"matched":matched,"graded":1});
    (counts, json!({"cer":cer, "differences":edits}), cer, edits)
}

pub fn grade(index: usize, raw: &str, edited: &str) -> (Value, String) {
    let (name, reference, _) = READINGS[index];
    if reference.is_empty() {
        return (json!({"trial":{"reading":name}}), "自由口述".into());
    }
    let target = if index == 3 { CLEAN } else { reference };
    let (_, original, before, _) = score(reference, raw);
    let (counts, refined, after, changes) = score(target, edited);
    let editing = json!({"score":counts, "trial":{"reading":name,"raw":original,"edited":refined,"clean_target":target!=reference}});
    let mut title = format!(
        "字错率    原稿 {:.1}%    整理稿 {:.1}%",
        before * 100.,
        after * 100.
    );
    if !changes.is_empty() {
        let examples = changes
            .iter()
            .take(5)
            .map(|[old, new]| {
                if old.is_empty() {
                    format!("多了「{new}」")
                } else if new.is_empty() {
                    format!("少了「{old}」")
                } else {
                    format!("{old} → {new}")
                }
            })
            .collect::<Vec<_>>()
            .join("、");
        title.push_str(&format!("\n{examples}"));
    }
    (editing, title)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn align_words_and_marks() {
        let (counts, _, _, changes) = score("开始，好！", "早开始,哈!");
        assert_eq!(
            counts,
            json!({"chars":3,"errors":2,"expected":2,"proposed":2,"matched":1,"graded":1})
        );
        assert_eq!(changes, vec![["", "早"], ["好", "哈"]]);
        let (editing, _) = grade(3, READINGS[3].1, CLEAN);
        assert_eq!(editing["score"]["errors"], 0);
        assert!(grade(4, "自由", "自由").0["score"].is_null());
    }
}
