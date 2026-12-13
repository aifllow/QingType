use crate::text::rx as re;
use std::borrow::Cow;

#[path = "layout.rs"]
mod layout;

pub(super) fn literal(s: &str) -> bool {
    s.contains(['“', '”', '「', '」', '『', '』', '‘', '’', '"', '`'])
        || s.matches('\'').nth(1).is_some()
}

macro_rules! adjust {
    ($s:ident, $($pattern:literal => $value:literal),+ $(,)?) => {
        $(if let Ok(Cow::Owned(next)) = fancy!($pattern).try_replacen(&$s, 0, $value) { $s = next; })+
    }
}

pub(super) fn clean(input: &str) -> String {
    let mut s = input.trim().to_owned();
    adjust!(s,
        r"(^|[，。！？、；,!?;\s])(?:(?:嗯+|呃+|唔+|额+)(?:[，、,\s]+|(?=[我你他她这那咱请])))+" => "$1",
        r"(^|[，、,])(?:那个|就是说|怎么说呢)[，、,]" => "$1",
        r"(我想|我们|我觉得|这个|可以|就是|然后|明天|今天|昨天|后天|下周|本周|上午|下午|晚上)(?:[，, ]?\1)+" => "$1",
        r"不用着急着(?=\p{Han})" => "不用急着",
        r"(?<=\p{Han})呃+[，、, ](?=\p{Han})" => ""
    );
    let trimmed = s.trim_matches(['，', '、', ',', ' ']);
    if trimmed.is_empty() { input } else { trimmed }.to_owned()
}

fn paired(a: &str, b: &str) -> bool {
    if let Some(condition) = a.strip_suffix("的话")
        && condition.chars().count() >= 2
        && !re!(r"听|转述|[说讲写读留]|([我你他她您]们?|大家|老师|刚才|之前)$").is_match(condition)
        && re!(r"^([我你他她]们?|咱们|大家)?(建议|希望|想|打算|可以|应该|需要|最好|请|就|会|能|再)")
            .is_match(b)
    {
        return true;
    }
    a.chars().count() > 3
        && [
            (
                re!(r"^(如果|假如|要是|一旦|只要|既然)"),
                re!(r"^.{0,5}(那么|那[我你他她]|就|便|则)"),
            ),
            (re!(r"^只有"), re!(r"^.{0,5}(才|方可)")),
            (
                re!(r"^(虽然|即使|尽管|哪怕|就算)"),
                re!(r"^.{0,5}(但是|但|却|仍然|还是|也)"),
            ),
            (re!(r"^(无论|不管)"), re!(r"^.{0,5}(都|也)")),
            (re!(r"^(由于|因为)"), re!(r"^.{0,5}(所以|因此|于是)")),
            (re!(r"^一方面"), re!(r"^另一方面")),
        ]
        .iter()
        .any(|(head, tail)| head.is_match(a) && tail.is_match(b))
}

fn sequence(a: &str, b: &str) -> bool {
    re!(r"(^|请|[你我他她]们?|大家|咱们|建议|打算|可以|需要|最好|不妨)先[^生前天例后进].+").is_match(a)
        && re!(r"^(今天|明天|后天|下周|下次|等会儿|稍后|之后|然后|接下来|到时候|晚上|下午|上午)?([你我他她]们?|咱们|大家)?再[^见次说]").is_match(b)
        || re!(r"^([我你他她]们?|咱们|大家)?(希望|建议|打算|计划)").is_match(a)
            && re!(r"^然后(还|就)?(可以|能)\p{Han}{2}").is_match(b)
}

fn list_marker(s: &str) -> bool {
    re!(r"^([一二三四五六七八九十]|第[一二三四五六七八九十][个点条项]?|(最后|另外|还有)(一[个点条项])?|(再|另)一[个点条项])(就)?是$").is_match(s)
}

fn question(sentence: &str) -> bool {
    let s = layout::body(sentence.trim());
    if re!(r"[\p{Han}A-Za-z\d+#%％‰] *吗$|(^|[，,])(对不对|行不行|好不好|是不是|可以不可以|怎么样)$|^(那|那么)?(你们?|您|我们|他|她|这个|那个|明天|后来|然后|你觉得|你说)呢$").is_match(s) {
        return true;
    }
    if re!(r"取决于|还没定|不知道|不清楚|再说(吧|了)?$|很重要$|很关键$|再看(吧|情况)?$|再决定|都[可行没不一]|就是|都得|的问题|的原因|的话|问问他|想知道|不确定|还(得|要)看|尚未|难说|由.{1,10}决定|是个?问题").is_match(s) {
        return false;
    }
    let direct = re!(r"^(请问|我想问一下|我想请问)[，,]?").replace(s, "");
    if re!(r"(^|[，,])(那|那么|现在|到底|还|这里|你们?|咱们|我们|大家|您){0,3}(有没有什么|有没有更|能不能再|可不可以再|应该怎么|该怎么|怎么才能)[^，,。？！]{2,}$").is_match(&direct)
        && !re!(r"^(无论|不管|至于|关于|需要|请|先|如果)|[看问查由]|确认|核对|决定|告诉|说明|讨论|提到|知道|都行|都可以|没有关系|说不准|不好说|再说|再看").is_match(&direct)
    {
        return true;
    }
    re!(r"(?x)
        ^(请问|我想请问|我想问一下|我想问问|还有|另外|那么)?[，,]?(那|那么)?
        (你们?觉得|您觉得|您|你们?|我们?|咱们|他们?|她们?)?(这个问题|这个|那个|这件事|这次)?
        (今天|明天|后天|现在|[下这本]周|[下这本]?周[一二三四五六日天])?(早上|上午|中午|下午|晚上|凌晨)?
        (到底|究竟|应该|该|要)?
        (谁|为什么|什么时候|几点|多久|(怎么|如何)(办|样|看|做|用|写|走|改|处理|解决|安排|操作|安装|设置|联系|打开|换|把)
        |去哪里|[在从]哪[里儿]|选哪[个种]|还?需要什么|(能不能|可不可以|要不要|有没有|是不是|能否|可否).)
        [^，,；;]*$").is_match(s)
        || re!(r"(为什么|怎么(办|做|样|安排|解决)|什么时候|哪[个里天]|几[点时]|多久|多少|能不能|可不可以|有没有|要不要|该不该)[^，]{0,22}呢$|^(你们?|您)觉得[^，]{0,16}哪[个种]").is_match(s)
}

fn link(left: &str, right: &str) -> Option<&'static str> {
    let (a, b) = (left.trim_end(), right.trim_start());
    if b.is_empty() || !re!(r"^[\p{Han}A-Za-z0-9]").is_match(b)
        || re!(r"^(谢谢|好的|对了|没关系|不用了|没问题|下一个|第[一二三四五六七八九十0-9]|另外|再见|换行|另起)").is_match(b)
    {
        return None;
    }
    if re!(r"^(不管|无论|如果|要是|假如|即便|尽管|虽然|只要|因为|既然).{3,}$").is_match(a)
        && re!(r"^([你我他她]们?|咱们|大家|它)?(可能|或许|仍然|还是|应该|也要|一定要|都要|最好)")
            .is_match(b)
    {
        return Some("，");
    }
    if re!(r"^(可是|但是|然后|比如说|再比如|因此|而且|还有|另外|不过|只是|所以|其实)(现在|目前|接下来|这次|刚才|今天|明天)?$").is_match(a) {
        return Some("，");
    }
    if re!(r"^(请|别|切勿|不要|不用|注意|记得|务必|明天|今天|收到)").is_match(b)
    {
        return None;
    }
    let open = re!(r"(?:好像|似乎|原因|目标|办法|任务|问题|重点|关键|要求|意思|打算|计划|想法|理由)是$").is_match(a)
        && !re!(r"^(那|这)个|^(不过|但是|可是|然后|还是|是|没|好|不|已经|所以|对了)").is_match(b)
        && re!(r"^\p{Han}{3}").is_match(b)
        || re!(r"\p{Han}{2}(?:用来|在于|之所以|之所以要|想知道为什么|弄明白为什么|想不通为什么|放到|送到|带到|搬到|交给|发给|寄给|转给|分享给|留给|比起)$").is_match(a)
            && re!(r"^\p{Han}{2}").is_match(b)
        || a.ends_with("到底")
            && re!(r"^(谁|什么|怎么|为什么|是不是|有没有|要不要|能不能|哪)|^\p{Han}{1,5}(哪里|哪儿|多少|什么)").is_match(b)
            && !re!(r"(坚持|追查|查|走|干|追究|负责|一竿子插)到底$").is_match(a)
        || re!(r"^(?:.{2,16}的|刚才|门口|楼下|桌上|路边|窗外|身边|前面|后面)[这那每某哪][辆栋封册趟盏本幅张双首只杯条套台份件间篇款]$").is_match(a)
            && re!(r"^(?:\p{Han}{1,6}的)?\p{Han}{1,4}(还在|已经|正在|刚刚|又|不见|找不到|被)\p{Han}").is_match(b)
            && !re!(r"^([你我他她它这那另]|剩下|其余|已经|然后|其实|还在)").is_match(b)
        || re!(r"(确认|检查|核对|查一下|看看)有没有$").is_match(a)
        && re!(r"^(新[的版本]|最新|其他|更[好快高大多]|能用|合适|可[用以选]|还没)").is_match(b)
        || re!(r"(有没有什么|有什么样的|有没有更|能不能再|能不能把|可不可以把|是不是应该|是为了|是因为|放在|取决于|希望能|想办法把|应该把|要不要把|还没有把)$").is_match(a)
        || matches!(a, "关于" | "针对" | "对于" | "按照" | "考虑到")
        || re!(r"^(我|我们|请|麻烦|帮我|给我)?(想|想要|准备|打算|希望)(找|推荐|挑|买|写|选)([这那另]一?|一)[份种本个条封套项段张款部台件]$").is_match(a)
            && re!(r"^[^，。！？有是没不]{2,16}的\p{Han}{1,4}$").is_match(b)
            && !re!(r"^(就|先|请|好|行|已经|不要|别|谢谢|明天|今天|现在|[你我他她]们?)").is_match(b)
        || re!(r"^(我|你|您|他|她|它|我们|你们|他们|咱们|大家)$").is_match(a)
            && re!(r"^(是不是|能不能|可不可以|有没有|要不要|应该|可能|还是|觉得|刚才|本来|希望|可以|准备|正在|已经|现在|打算|想要|需要|通过)").is_match(b);
    open.then_some(
        if b.as_bytes()[0].is_ascii_alphanumeric() && a == left && b == right {
            " "
        } else {
            ""
        },
    )
}

fn clauses(s: &str) -> String {
    let marks = ['，', '。', '！', '？', '；', '：', '\n'];
    let mut pieces = Vec::<(&str, &str)>::new();
    for group in s.split_inclusive(marks) {
        let clause = group.trim_end_matches(marks);
        let mark = &group[clause.len()..];
        if let Some(&(prev, boundary)) = pieces.last()
            && matches!(boundary, "。" | "，")
        {
            let i = pieces.len() - 1;
            let subject = i > 0
                && pieces[i - 1].1.is_empty()
                && list_marker(pieces[i - 1].0)
                && re!(r"^\p{Han}{2,4}$").is_match(prev)
                && re!(r"^(需要|应该|必须|可以|还要|也要|要)[^不要是么]").is_match(clause);
            if boundary == "。"
                && (subject || list_marker(prev) && re!(r"^\p{Han}").is_match(clause))
            {
                pieces[i].1 = "";
            } else if sequence(prev, clause)
                || paired(prev, clause)
                || (prev.starts_with('等') && prev.ends_with("以后") && clause.starts_with("我们"))
            {
                pieces[i].1 = "，";
                if i > 0
                    && pieces[i - 1].1 == "，"
                    && paired(prev, clause)
                    && pieces[i - 1].0.chars().count() >= 7
                    && prev.chars().count() + clause.chars().count() >= 12
                {
                    pieces[i - 1].1 = "。";
                }
            } else if boundary == "。"
                && (i == 0 || pieces[i - 1].1 != "？")
                && let Some(mark) = link(prev, clause)
            {
                pieces[i].1 = mark;
            } else if i > 0
                && matches!(pieces[i - 1].1, "。" | "，")
                && matches!(
                    prev,
                    "不对" | "说错了" | "我说错了" | "我是说" | "更正一下" | "准确地说" | "改一下"
                )
                && re!(r"^(应该是|改[为成到]|换成|我是说|准确地说|说错了)").is_match(clause)
            {
                pieces[i - 1].1 = "，";
                pieces[i].1 = "，";
            }
        }
        pieces.push((clause, mark));
    }
    let mut result = String::with_capacity(s.len());
    for (clause, mark) in pieces {
        let cut = re!(r"([你我他她]们|大家|咱们)(也要|也会|也能|就会|就要|就得|才会|才能|还是|都要|都会|都能|就去|就改)|但是|那么|因此|所以|另一方面")
            .find(clause).map(|m| clause.split_at(m.start())).filter(|(a,b)| paired(a,b));
        if let Some((a, b)) = cut {
            result.push_str(a);
            result.push('，');
            result.push_str(b);
        } else {
            result.push_str(clause);
        }
        result.push_str(mark);
    }
    result
}

pub fn repair(input: &str) -> String {
    if literal(input) {
        return input.to_owned();
    }
    let mut s = input.to_owned();
    adjust!(s,
        r"(^|[，。！？； ])(今天|明天|后天|昨天|[下本这]?周[一二三四五六日天])(早上|上午|中午|下午|晚上|凌晨)((?:\d{1,2}|[一二两三四五六七八九十]{1,2})点(?:半|\d{1,2}分)?\p{Han}{2,8}?)[，。 ]?(?:呃+|嗯+|不对|说错了)[，。 ]?(\2(?!\3)(?:早上|上午|中午|下午|晚上|凌晨)\4)(?=[，。 ]?不是\3(?:[，。！？； ]|$))" => "$1$5"
    );
    s = clean(&s);
    if let Some((first, second)) = s.split_once("2一个是")
        && re!(r"[两三四五六七八九几][点条项个](问题|建议|原因|要求|方面|事情|变化|想法|意见|好处)[^，。！？；：\n]{0,16}[，。；：]一是[\p{Han}A-Za-z，。 ]{3,100}[。；]$").is_match(first)
        && re!(r"^\p{Han}{3}").is_match(second)
        && ![first, second].iter().any(|s| {
            re!(r"[\d¥￥$元块钱价费折贵]|金额|预算|成本|便宜|划算|底线|[上下]限|编号|序号|货号").is_match(s)
        })
    {
        s = s.replacen("2一个是", "二是", 1);
    }
    adjust!(s,
        r"([我你他她])\1+(?=[想希需能会的在把要说觉])" => "$1",
        r"(需要|想要|希望|可以|[我你他她]们?(?:认为|觉得|希望|打算|准备|需要|应该))[，、 ]?\1+" => "$1",
        r"(需要|想要)要(?=[做看说设准备处提去考])" => "$1",
        r"(^|[，。！？；\n])([我你他她]们?)。(?=看看|试试|听听|说说|告诉|帮忙|允许|正在|打算|认为|知道|希望|觉得|愿意|需要|想要|想问)" => "$1$2",
        r"(?<=\p{Han})嗯+[，、](?=\p{Han})" => "，",
        r"(?<=\p{Han})嗯+。(?=要|应该|必须|需要|可以|能|才)" => "",
        r"(^|[。！？\n])(?:然后的话|那个就是说)[，。]?" => "$1",
        r"(^|[。！？\n])(?:嗯|呃|啊)+[。，、]?(?=我|你|请|麻烦|这个|所以)" => "$1",
        r"(^|[。！？\n])([我你他她]们?(?:认为|觉得|希望|打算|准备|想))。(?=\2)" => "$1",
        r"(会)。(?=自动|继续|优先|根据)" => "$1",
        r"([把将](?:一个|这个|那个|哪些|这些|这份|那份|这段|那段|这几个|那几个)|对于|包括|为了|如果|比如|根据|比较|(?<!变)更|把|让|以及|(?<![平温缓柔饱总])和|正在|都是在|主要是在|没有进行|需要进行|正在进行|[我你他她]们?愿意(?!。请)|我打算|我希望|我们准备|不太|还不够|(?:具备|达到|有)了?一定的|(?:发送|推送|同步|转发|连接|上传|保存)到(?:[我你他她]的)?|[我你他她]们?(?:觉得|认为|想要|希望|打算|需要|准备)|请帮我|麻烦你|我想(?=。(?:请|问|让|把|在|先|再|用|看看|知道|确认|了解))|越来越|能不能|我的建议是)。[ \t]*(?=[\p{Han}\d])" => "$1",
        r"((?:我|我们|请|可以|打算|准备|想)在|把|让|以及|需要|对于|根据|包括|(?:发送|同步|连接|上传|保存)到(?:[我你他她]的)?)。[ \t]*(?=[-+~/._]*[A-Za-z])" => "$1 ",
        r"(?<=[A-Za-z0-9+#])。[ \t]*(?=上(?:的|使用|试用|运行|测试|安装|打开|部署)|的(?!确|士)\p{Han})" => " ",
        r"(?<=\p{Han})。(?=的(?!确|士)\p{Han})|。(?=来进行|来做|去进行|地进行|以及|或者是|和(?:各|其他|那些|这些)|并且还)" => "",
        r"(?<![好是对行])的。(?=结果|时候|内容|地方|问题|原因|方案|功能|方式|测试|录音|文件|工作|项目)" => "的",
        r"((?:刚才|刚刚|提到|说过|遇到|看到|需要|推荐|调整|准备|修改|讨论)的)[。，](?=文件|材料|文档|方案|内容|数据|项目|建议|意见|问题|想法|需求)" => "$1",
        r"(早上|上午|中午|下午|晚上|凌晨)。(?=\d{1,2}[:：点时]|[一二两三四五六七八九十]{1,2}点)" => "$1",
        r"(今天|明天|后天|周[一二三四五六日天])。(?=(?:早上|上午|中午|下午|晚上|凌晨)(?:\d{1,2}[:：点时]|[一二两三四五六七八九十]{1,2}点))" => "$1",
        r"(同时|另外|而且|还有|不过|当然|所以)呢?。(?=[\p{Han}A-Za-z])" => "$1，",
        r"(^|[。！？、，\n])(请问|我想请问|我想问一下|我想问问)。(?=[\p{Han}A-Za-z])" => "$1$2，",
        r"(^|[。！？；，：\n])((?:请|劳烦|麻烦)(?:您|你们?|大家)|(?:您|你们?)?(?:能否|可否|可不可以))。[ \t]*(?=再|帮|把|先|看|核|确|说|稍|保|别|不要|发|麻烦|劳烦|继续|告诉|通知|安排|联系|修改|检查|回答|提供|给|转发|等一)" => "$1$2",
        r"(^|[。！？；，：\n])(您|你们?)。(?=能|可否|可以|方便)" => "$1$2",
        r"(^|[。！？；，：\n])((?:如果|要是)?方便的话)。?(?=麻烦|劳烦|请您)" => "$1$2，",
        r"(?<=[A-Za-z+#])。(?=吗(?:。|？|\n|$))" => " ",
        r"(?<=[\p{Han}\d%％‰])。(?=吗(?:。|？|\n|$))" => "",
        r"(^|[。！？\n])((?:在|今天|昨天|明天|刚才|上周|上午|下午|晚上)[\p{Han} ]{1,16}(?:的路上|的途中|的时候|的过程中|的同时))。(?=我|你|他|她|大家|突然|发现)" => "$1$2，",
        r"(^|[。！？；，\n])((?:请|麻烦|先把|保留|记得|务必|一定要|尽量|如果|虽然|一方面)[^。！？；，\n]{2,28}?)(?=也别|也不要|也请|也记得|但不要|但是|另一方面)" => "$1$2，",
        r"((?:备份|保存|复制|导出|下载|检查)(?:好|完|一下)?(?:原始|这些|这份|当前|所有)?(?:文件|资料|记录|数据|文档|代码|附件))(?=(?:不要|别|切勿)(?:删除|删掉|覆盖|修改|发送|上传|转发))" => "$1，",
        r"((?:周|星期)[一二三四五六日天]|今天|明天|后天|[\d零一二三四五六七八九十两]{1,3}点半?)[，。]?(不对|说错了|我说错了|更正一下)[，。]?(?=(?:应该是|改成|改到|改为)?(?:[本下这]?(?:周|星期)[一二三四五六日天]|今天|明天|后天|[\d零一二三四五六七八九十两]{1,3}点))" => "$1，$2，"
    );
    let mut out = String::new();
    for part in
        layout::arrange(clauses(&s)).split_inclusive(['。', '！', '？', '；', ';', '!', '?', '\n'])
    {
        let sentence = part.trim_end_matches(['。', '\n']);
        if !part.ends_with(['！', '？', '；', ';', '!', '?']) && question(sentence) {
            out.push_str(sentence);
            out.push('？');
            if part.ends_with('\n') {
                out.push('\n');
            }
        } else {
            out.push_str(part);
        }
    }
    paragraphs(out.trim())
}

fn paragraphs(s: &str) -> String {
    if s.contains('\n') {
        return s.to_owned();
    }
    let greeting = re!(
        r"^(尊敬的\p{Han}{2,12}|各位(同事|老师|领导|伙伴)|\p{Han}{1,4}(老师|经理|主任|总监|女士|先生))([，, ]?(大家好|您好|你们好))?[：:！!。，]"
    );
    let mut result = String::new();
    let mut size = 0;
    let long = s.chars().count() >= 110;
    let mail = greeting.is_match(s) || s.contains("查收附件");
    for sentence in s.split_inclusive(['。', '！', '？']) {
        let n = sentence.chars().count();
        let topic = re!(r"^(另外|还有|接下来|至于|最后|不过|同时|其次|然后|所以|关于|比如|举个例子|第[一二三四五六七八九]|[一二三四五六七八九十]是)").is_match(sentence);
        if long && (size >= 55 && topic || size >= 95 && size + n > 155)
            || mail
                && size > 0
                && (greeting
                    .find(&result)
                    .is_some_and(|m| m.end() == result.len())
                    || re!(r"^(此致|顺祝|祝您|感谢(您|各位|大家)的)").is_match(sentence))
        {
            result.push_str("\n\n");
            size = 0;
        }
        result.push_str(sentence);
        size += n;
    }
    result
}

pub(super) fn pauses(text: &str, tokens: &[String], times: &[f32]) -> String {
    if tokens.len() != times.len()
        || tokens.concat() != text
        || text.contains(['“', '”', '「', '」', '"', '\x60'])
        || times.iter().any(|t| !t.is_finite() || *t < 0.)
        || times.windows(2).any(|t| t[1] < t[0])
    {
        return text.to_owned();
    }
    let mut gaps = Vec::new();
    let mut onsets = Vec::new();
    let mut last = None;
    let mut pos = 0;
    for (word, &time) in tokens.iter().zip(times) {
        if word.chars().any(char::is_alphanumeric) {
            let han = re!(r"^\p{Han}$").is_match(word);
            if let Some((prev, was_han)) = last {
                let gap = time - prev;
                if han && was_han && (0.055..=0.55).contains(&gap) {
                    gaps.push(gap);
                }
                if han {
                    onsets.push((pos, gap));
                }
            }
            last = Some((time, han));
        }
        pos += word.len();
    }
    gaps.sort_by(f32::total_cmp);
    let beat = if gaps.len() >= 4 {
        gaps[gaps.len() / 2]
    } else {
        0.20
    };
    let mut result = String::new();
    let mut from = 0;
    for (pos, gap) in onsets {
        if gap < (1.8 * beat).max(0.32) {
            continue;
        }
        let left = text[from..pos].trim_end_matches('，');
        let strong = gap >= (2.5 * beat).max(0.48);
        let mark = left.len() != pos - from;
        let a = left
            .rsplit(['，', '。', '！', '？', '；', '：'])
            .next()
            .unwrap_or("");
        let b = &text[pos..];
        if !re!(r"\p{Han}$").is_match(a) || re!(r"(请|别|想|要|应该|需要|可以|可能|能|打算|再|就|会|没有|不要|不能|直接|希望|得|去|然后|告诉|通知|提醒|帮|把|请问|如果|认为|觉得|以及|对于|说|是|的)$").is_match(a) { continue; }
        let cut = if strong && matches!(a,"另外"|"还有"|"最后"|"不过"|"同时") || sequence(a,b) || paired(a,b) { '，' }
            else if a.chars().count() < 4 { continue }
            else if re!(r"^(请(先|把|帮|问|在|您|你|大家|确认|检查|回复|看|核对|注意|记得)|麻烦|帮我|让我们|我希望|我想|能不能|你能|别忘|记得)").is_match(b)
                || strong && mark && re!(r"^(今天|明天|后天|下周|另外|还有|最后|接下来|然后|至于|关于)").is_match(b) { '。' }
            else if strong && !mark && re!(r"^(我|你|他|她|咱们|大家|用户|系统|团队|公司|现在|目前|这次|这里)").is_match(b)
                && re!(r"(了|完毕|完成|清楚|没问题|收到|了吗)$").is_match(a) {
                if a.ends_with('吗') { '？' } else { '。' }
            } else { continue };
        result.push_str(left);
        result.push(cut);
        from = pos;
    }
    result.push_str(&text[from..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punctuation_corpus() {
        for line in include_str!("punctuation.tsv").lines() {
            let (source, target) = line.split_once('\t').unwrap();
            assert_eq!(repair(source), target);
            assert_eq!(repair(target), target);
        }
    }

    #[test]
    fn spoken_layout_survives_another_pass() {
        for (spoken, expected) in [
            (
                "开会啦！另起一段。大家到齐了吗。",
                "开会啦！\n\n大家到齐了吗？",
            ),
            ("行程，另起一行，下午三点见。", "行程\n下午三点见。"),
            ("先别上传。换行。等我确认。", "先别上传。\n等我确认。"),
            (
                "小周你好。开始下一行。资料收到了。开始新的一段。周五见！",
                "小周你好。\n资料收到了。\n\n周五见！",
            ),
            (
                "今天有两件事。第一，几点见面。第二，谁负责接待。",
                "今天有两件事。\n第一，几点见面？\n第二，谁负责接待？",
            ),
            (
                "请注意。另起一段。第一步。检查文件。第二步。别删备份！",
                "请注意。\n\n第一步，检查文件。\n第二步，别删备份！",
            ),
            (
                "我要说三点，第一，再等等，第二，别提交，第三，辛苦啦！",
                "我要说三点：\n第一，再等等。\n第二，别提交。\n第三，辛苦啦！",
            ),
            (
                "第1点，保留 3.12.2。第2点，别用账号 8031。",
                "第1点，保留 3.12.2。\n第2点，别用账号 8031。",
            ),
        ] {
            assert_eq!(repair(spoken), expected);
            assert_eq!(repair(expected), expected);
        }
    }

    #[test]
    fn pauses_inside_a_request() {
        for (spoken, expected) in [
            ("而且今天。我们还有时间。", "而且今天，我们还有时间。"),
            ("请确认有没有。最新版本。", "请确认有没有最新版本。"),
            (
                "我想问一下，有没有更方便的办法。",
                "我想问一下，有没有更方便的办法？",
            ),
            (
                "太费时间了，有没有什么。更方便的办法。",
                "太费时间了，有没有什么更方便的办法？",
            ),
            (
                "无论用哪种纸。可能都需要重新排版。",
                "无论用哪种纸，可能都需要重新排版。",
            ),
            ("我想找一本。介绍天文的书。", "我想找一本介绍天文的书。"),
            ("你们。是不是应该。再试一次。", "你们是不是应该再试一次？"),
        ] {
            assert_eq!(repair(spoken), expected);
            assert_eq!(repair(expected), expected);
        }
        for s in [
            "方案表决通过。明天开工。",
            "没有必要。继续保留原件。",
            "谁来处理？我。可以开始了。",
            "他们没有考虑到。继续保留原件。",
            "资金问题已经考虑到。大家可以放心。",
            "我需要一台。公司有现成的电脑。",
            "不需要买一本。家里有新的书。",
            "我们通过。小张没有通过。",
            "我有一份。王老师也有一份。",
            "我们已经决定，是否可以参赛由组委会裁定。",
            "就买红色的那个。外面下雨了。",
            "如果打瞌睡就会迟到。你要早点休息。",
            "请确认，有没有其他安排。",
            "我还有一些。别再送了。",
            "我们有一种。他们有两种。",
            "能不能通过，明天就知道了。",
        ] {
            assert_eq!(repair(s), s);
        }
    }

    #[test]
    fn pauses_inside_incomplete_predicates() {
        for s in [
            "这次的目标是。找出差异。",
            "我准备把文件交给。负责审核的同事。",
            "门口那辆。红色的自行车不见了。",
        ] {
            assert_eq!(repair(s), s.replacen('。', "", 1));
        }
        for s in [
            "我们要坚持到底。大家都在等结果。",
            "我决定追查到底。他没有权力阻止。",
            "我会负责到底。怎么了？",
            "我选这本。剩下的给她。",
            "我选门口那辆。剩下的归你。",
            "就要桌上那本。价钱好说。",
            "就挑刚才那只。另一只送人。",
            "我选你推荐的那本。剩下的还在书架上。",
            "门口那辆。另一辆已经开走了。",
            "我买了这辆。车主昨天就来了。",
            "我买了这只。另一只留给你。",
            "先看这篇。下一篇留到明天。",
            "我选这本。你选哪本？",
            "这当然不是。我们再确认一下。",
            "我的意思是。不要替我决定。",
            "我买了这辆。明天开回家。",
        ] {
            assert_eq!(repair(s), s);
        }
    }

    #[test]
    fn punctuation_uses_speaking_rate() {
        let after_five = |s: &str, delay: f32| {
            let words: Vec<_> = s.chars().map(|c| c.to_string()).collect();
            let times = (0..words.len())
                .map(|i| i as f32 * 0.14 + if i >= 5 { delay } else { 0. })
                .collect::<Vec<_>>();
            pauses(s, &words, &times)
        };
        let s = "资料收到了请检查附件。";
        assert_eq!(after_five(s, 0.28), "资料收到了。请检查附件。");
        assert_eq!(
            after_five("天气好的话我希望能出门。", 0.8),
            "天气好的话，我希望能出门。"
        );
        for d in [0., f32::NAN, -1.] {
            assert_eq!(after_five(s, d), s);
        }
    }

    #[test]
    fn punctuation_breaks_long_lists_between_items() {
        let a = "一是。".to_owned() + &"大家出发前记得看天气预报。".repeat(5);
        let b = "二是。".to_owned() + &"把行李放到指定的地方。".repeat(5);
        let text = repair(&format!("{a}{b}"));
        assert_eq!(text, format!("{}\n\n{}", repair(&a), repair(&b)));
        assert_eq!(repair(&text), text);
    }
}
