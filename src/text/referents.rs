use super::{head, rx, tail};
fn noun() -> &'static regex::Regex {
    rx!(
        r##"(?i)(?P<woman>女(?:同事|同学|老师|工程师|医生|员工|学生|生|孩|士|性|儿)|姐妹|姐姐|妹妹|妈妈|母亲|女士|太太|妻子|奶奶|阿姨)|(?P<man>男(?:同事|同学|老师|工程师|医生|员工|学生|生|孩|士|性)|兄弟|哥哥|弟弟|爸爸|父亲|先生|丈夫|爷爷|儿子)|(?P<person>用户|开发者|工程师|程序员|设计师|同事|同学|老师|学生|同伴|队友|朋友|同僚|客户|顾客|员工|职员|人员|嘉宾|选手|孩子|小朋友|家长|家人|医生|护士|患者|经理|负责人|领导|成员|同胞|代表|志愿者|读者|观众|大家|人们|(?:[两三四五六七八九十几多]|这些|那些|[2-9]|[1-9][0-9]+)个?人)|(?P<thing>语音(?:识别|输入|听写)?|键盘(?:输入)?|输入法|输入方式|输入模式|打字|听写|文字输入|软件|程序|应用|模块|组件|系统|服务器|进程|线程|模型|工具|接口|插件|功能|平台|浏览器|设备|硬件|显卡|芯片|电脑|手机|平板|鼠标|机器|打印机|耳机|算法|版本|数据库|数据集|文件|文档|图片|录音|音频|样本|样板|方案|选项|产品|方法|问题|物品|东西|动物|宠物|小?猫|小?狗|植物|桌子|椅子|汽车|自行车|(?:Linux|Windows|macOS|Android|iOS|Ubuntu|Python|JavaScript|Java|GitHub|GitLab|Chrome|Firefox|Safari|Edge|CUDA|CPU|GPU|API|SDK|ChromeOS|React|Docker|VSCode|iPhone|iPad|TypeScript|MySQL|Redis|PostgreSQL)(?:[- ]?\d+(?:\.\d+)*)?)"##
    )
}
fn many() -> &'static regex::Regex {
    rx!(
        r##"(?:^|[^第.\d])(?:这些|那些|所有|多个|[两二三四五六七八九十百几多数]|[2-9]|[1-9][0-9]+)(?:十几?|个|款|套|份|种|位|名|台|只|条|项|段|张|家|批|类|部|组)?(?:不同的?|新的?|旧的?|主要的?|独立的?|大|小|开源的?|本地的?)? *$"##
    )
}
fn classifier() -> &'static regex::Regex {
    rx!(
        r##"(?:^|[^第.\d])(?:这些|那些|所有|多个|[两二三四五六七八九十百几多数]|[2-9]|[1-9][0-9]+)(?:台|款|份|辆|套|架|棵|件|支|幅)"##
    )
}
fn group() -> &'static regex::Regex {
    rx!(
        r##"^(?:大家|人们|姐妹|兄弟|(?:[两三四五六七八九十几多]|这些|那些|[2-9]|[1-9][0-9]+)个?人)$"##
    )
}
fn joint() -> &'static regex::Regex {
    rx!(r##"^(?: *[AB12]? *(?:和|及|跟|与|以及|还有|、|或|或者|/|加上) *(?:新的?|旧的?|大|小)?)$"##)
}
fn next() -> &'static regex::Regex {
    rx!(r##"^.{0,4}(?:都|分别|各自|一起|各有)"##)
}
fn stop() -> &'static regex::Regex {
    rx!(r##"[。！？!?；;]+"##)
}
fn switch() -> &'static regex::Regex {
    rx!(r##"\n\s*\n|换个话题|说到另外|至于|说回"##)
}
fn literal() -> &'static regex::Regex {
    rx!(
        r##"[“”"'‘’\x60「」『』《》]|代词|同音|拼写|写法|写成|写作|读作|念作|复述|说的是|指的是|发音|说成|听成|读成|转写|误听|误识别|识别成|叫作|叫做|原文|称呼|改成|改为|替换|改写|单人旁|女字旁|宝盖头|这个字|这个词|这两个字|这两个词"##
    )
}
fn quoted() -> &'static regex::Regex {
    rx!(
        r##"“[^”]*(?:”|$)|「[^」]*(?:」|$)|『[^』]*(?:』|$)|《[^》]*(?:》|$)|"[^"]*(?:"|$)|\x60[^\x60]*(?:\x60|$)"##
    )
}
fn contrast() -> &'static regex::Regex {
    rx!(r##"[他她它]们?(?:之间)?[，, ]*(?:和|与|或|、|/|而?不是|写成|改成) *[他她它]们?"##)
}
fn block_left() -> &'static regex::Regex {
    rx!(
        r##"(?:其|吉|排|利|维|无|非|任由|问|告诉|联系|转告|提醒|通知|邀请|采访|请教|授权|允许|寄给|给|抄送|交给|拜托|谢谢|麻烦|是|由|归|属于|来自|请|跟|向|和|找|等|等着|叫|见过|看到|看了|陪|认识|讨厌|喜欢|帮助|支持|见到|安慰|联系过|问过|听到|训练|培训|[_@#./\\=-]) *$"##
    )
}
fn block_right() -> &'static regex::Regex {
    rx!(
        r##"^(?:人|乡|国|处|日|方|者|山|家|爸|妈|哥|姐|妹|弟|允许|同意|拒绝|授权|[A-Za-z0-9_@#./\\=])"##
    )
}
fn human_verb() -> &'static regex::Regex {
    rx!(
        r##"^(?:之间)?(?:的)?(?:也|还|要|都|会|已经|正在|准备|明天|今天|一起){0,4}(?:说|觉得|认为|开会|参会|发言|到场|见面|请假|上班|下班|讨论|吃饭|签字|负责|出差|打电话|回复|同意|反对|建议|希望|答应|打算|决定|姓名|意见|生病|病了|回家|辞职|上学|考试|结婚|同事|朋友|孩子|告诉|参加|公司|提议|提出|打算|买的|做的|写的|发给|帮忙|研发|开发的|团队)"##
    )
}
fn tech_verb() -> &'static regex::Regex {
    rx!(
        r##"^(?:之间)?(?:的)?(?:也|还|要|都|会|可以|能|已经|正在){0,4}(?:运行|安装|部署|启动|崩溃|卡顿|占用|兼容|耗电|版本|显存|内存|接口|性能|参数|延迟|配置|联动|互通|同步|连接|功能|耗时|支持|价格|工作原理)"##
    )
}

fn choose(left: &str, right: &str, plural: bool) -> Option<char> {
    if block_left().is_match(left) || block_right().is_match(right) {
        return None;
    }
    let context = switch().split(left).last()?;
    let sentences: Vec<_> = stop().split(context).collect();
    let mut before = *sentences.last()?;
    if !noun().is_match(before) && sentences.len() > 1 {
        before = sentences[sentences.len() - 2]
    }
    if literal().is_match(before) || literal().is_match(stop().split(right).next()?) {
        return None;
    }
    let mut kind = None;
    let mut grouped = false;
    let mut end = None;
    for cap in noun().captures_iter(before) {
        let m = cap.get(0)?;
        let (a, b) = (&before[..m.start()], &before[m.end()..]);
        let ascii = |c: char| c.is_ascii_alphabetic() || c == '_';
        if m.as_str().is_ascii() && (a.ends_with(ascii) || b.starts_with(ascii)) {
            continue;
        }
        let k = (1..=4).find(|&i| cap.get(i).is_some())?;
        kind = Some(match kind {
            Some(t) if t != k => {
                if k == 4 || t == 4 {
                    return None;
                } else {
                    3
                }
            }
            _ => k,
        });
        grouped |= many().is_match(tail(a, 12))
            || group().is_match(m.as_str())
            || b.starts_with('们')
            || next().is_match(head(b, 6))
            || end.is_some_and(|i| joint().is_match(&a[i..]));
        end = Some(m.end());
    }
    if left.ends_with(|c: char| c.is_ascii_alphanumeric()) && end != Some(before.len()) {
        return None;
    }
    if kind.is_none() && plural && classifier().is_match(before) {
        kind = Some(4);
        grouped = true
    }
    if grouped != plural {
        return None;
    }
    match kind? {
        4 if human_verb().is_match(right) => None,
        4 if plural
            || tech_verb().is_match(right)
            || (right.is_empty()
                && (rx!(r"[，。！？；,;!?] *$").is_match(left)
                    || end == Some(left.trim_end().len()))) =>
        {
            Some('它')
        }
        4 => None,
        _ if tech_verb().is_match(right) => None,
        1 => Some('她'),
        2 => Some('他'),
        3 if plural => Some('他'),
        _ => None,
    }
}
pub(super) fn resolve(text: &str, before: &str, after: &str, protected: &[&str]) -> String {
    if !text.contains(['他', '她', '它']) {
        return text.into();
    }
    let prefix = tail(before, 96);
    let full = format!("{prefix}{text}{}", head(after, 32));
    let mut out = text.to_string();
    let mut blocked: Vec<_> = quoted()
        .find_iter(&full)
        .chain(contrast().find_iter(&full))
        .map(|m| m.range())
        .collect();
    for name in protected {
        blocked.extend(full.match_indices(name).map(|(i, n)| i..i + n.len()))
    }
    for m in rx!(r"[他她它]们?")
        .find_iter(&full)
        .filter(|m| m.start() >= prefix.len())
    {
        let i = m.start() - prefix.len();
        if i >= text.len() {
            break;
        }
        if blocked.iter().any(|r| r.contains(&m.start())) {
            continue;
        }
        let left = tail(&full[..m.start()], 96);
        let right = head(&full[m.end()..], 32).trim_start();
        let plural = m.as_str().ends_with('们');
        if let Some(c) = choose(left, right, plural) {
            if c == '他'
                && m.as_str().starts_with('她')
                && plural
                && !noun().captures_iter(left).any(|n| n.name("man").is_some())
            {
                continue;
            }
            out.replace_range(i..i + 3, &c.to_string())
        }
    }
    out
}
#[test]
fn agreement() {
    for (prefix, a, b) in [
        ("语音和键盘输入，", "他们", "它们"),
        ("两位同事，", "它们之间", "他们之间"),
        ("女工程师，", "他", "她"),
        ("Python 和 Java。", "他们之间", "它们之间"),
        ("两个模型。", "他们说", "他们说"),
        ("两位工程师正在调试两台设备，", "他们", "他们"),
    ] {
        assert_eq!(resolve(a, prefix, "", &[]), b)
    }
}
