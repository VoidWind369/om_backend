//! 指令解析。
//!
//! 旧实现是一长串 `if '关键字' in content`，顺序即优先级。这里保留同样的
//! 判定顺序（换成显式枚举，便于审计和单测），但把两件事理顺：
//!
//! 1. **匹配用「紧凑串」**：去掉所有空白、把 `井`/`＃` 归一成 `#`，
//!    这样用户在手机上打全角符号、顺手加空格都不影响识别；
//! 2. **取文本用「原串」**：部落名、开战时间这类字段要保留空格，
//!    只把全角 `#` 归一，再做分割。
//!
//! 旧代码这两件事混在同一个字符串上，导致「添加部落#标签#带空格的部落名」
//! 只有在不加空格时才正确。

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Menu,
    /// 「管理指令」：主菜单点进来的二级菜单，列出管理类指令按钮（一页放下）
    AdminMenu,
    /// 「成员指令」：主菜单点进来的二级菜单，列出成员类指令按钮（一页放下）
    MemberMenu,
    Register {
        tag: String,
        opponent: Option<String>,
    },
    ClanInfo {
        tag: String,
    },
    Diary {
        tag: String,
        page: Option<String>,
    },
    /// 「我的身份」/「我的部落」，page 从 1 起；None 表示指令没带页码，默认第一页
    Me {
        page: Option<usize>,
    },
    /// 私聊取网站登录码（6 位验证码），群聊里会提示改私聊
    Login,
    /// 按身份号查该身份号绑定的部落，page 从 1 起；None 表示默认第一页
    QueryIdentity {
        id: String,
        page: Option<usize>,
    },
    Permissions,
    AddClan {
        tag: String,
        name: String,
        worm: bool,
    },
    ReRegister {
        tag: String,
    },
    SetState {
        tag: String,
        state: String,
    },
    SetName {
        tag: String,
        name: String,
    },
    AdjustScore {
        tag: String,
        offset: Option<String>,
        score: Option<String>,
    },
    OpenBattle,
    PublishTime {
        time: String,
        is_40: bool,
    },
    RefreshScore {
        tag: String,
    },
    Reverse {
        tag: String,
        offset: Option<String>,
    },
    ReverseRound {
        tag: String,
        round: String,
    },
    AllTickets,
    AddTicket {
        tag: String,
        num: String,
    },
    DeleteTicket {
        id: String,
    },
    QueryTicket {
        tag: String,
    },
    RemoveAdmin {
        id: String,
    },
    AddAdmin {
        id: String,
        name: String,
        powers: String,
    },
    ListAdmins {
        alliance: String,
    },
    AddContact {
        account_id: String,
        tag: String,
    },
    RemoveContact {
        account_id: String,
        tag: String,
    },
    ChangeAlliance {
        tag: String,
        alliance: String,
    },
    BalanceScore {
        delta: String,
        max: String,
    },
    BattleTime,
    /// 关键字命中但参数不够，回一句用法而不是「程序错误」
    Invalid {
        hint: &'static str,
    },
    /// 不是任何一条已实现的指令。机器人对它**不回复**，
    /// 也不去后端换登录态（否则闲聊会白跑一次 /bot/session，
    /// AUTO_CREATE_ACCOUNT 开启时还会给无关消息建号）。
    Unknown,
}

/// 去空白 + 全角符号归一，用于「识别指令」
pub fn compact(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !ch.is_whitespace())
        .map(|ch| match ch {
            '井' => '#',
            '＃' => '#',
            other => other,
        })
        .collect()
}

/// 只归一分隔符、保留空白，用于「取文本参数」
fn readable(raw: &str) -> String {
    raw.replace('井', "#").replace('＃', "#")
}

fn parts(compact: &str) -> Vec<&str> {
    compact.split('#').collect()
}

fn tag_of(parts: &[&str], index: usize) -> String {
    format!("#{}", parts[index].trim())
}

/// 取 `#页码`，只接受正整数；缺省或非法一律 None（调用方默认第一页）。
fn page_of(parts: &[&str], index: usize) -> Option<usize> {
    parts
        .get(index)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|page| *page > 0)
}

/// 从保留空白的原串里取第 index 段
fn text_part(raw: &str, index: usize) -> Option<String> {
    readable(raw)
        .split('#')
        .nth(index)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn parse(raw: &str) -> Command {
    let compact = compact(raw);
    let p = parts(&compact);

    // 顺序与旧实现严格一致，避免「对战#」被「部落对战#」之外的规则抢先命中
    // 二级菜单必须排在「指令」之前：它俩都含「指令」二字，否则会被主菜单抢先。
    if compact == "管理指令" {
        return Command::AdminMenu;
    }
    if compact == "成员指令" {
        return Command::MemberMenu;
    }
    if compact.contains("指令") {
        return Command::Menu;
    }

    // 网站登录码：只认整条「登录」（或「登录码」「网站登录」），避免和别的指令抢关键字
    if compact == "登录" || compact == "登录码" || compact == "网站登录" {
        return Command::Login;
    }

    if compact.contains("部落对战#") || compact.contains("对战#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：部落对战#我方标签#对手标签",
            };
        };
        let opponent = p
            .get(2)
            .filter(|value| !value.is_empty())
            .map(|value| format!("#{}", value.trim()));
        return Command::Register {
            tag: tag_of(&p, 1),
            opponent,
        };
    }

    if compact.contains("查询部落#") || compact.contains("查部落#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：查询部落#部落标签",
            };
        };
        return Command::ClanInfo { tag: tag_of(&p, 1) };
    }

    if compact.contains("查询日记#") || compact.contains("查日记#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：查询日记#部落标签#页码",
            };
        };
        let page = p
            .get(2)
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string());
        return Command::Diary {
            tag: tag_of(&p, 1),
            page,
        };
    }

    if compact.contains("我的身份") || compact.contains("我的部落") {
        // 「我的身份#2」翻页；没有页码就是第一页
        return Command::Me {
            page: page_of(&p, 1),
        };
    }

    if compact.contains("查询身份#")
        || compact.contains("查身份#")
        || compact.contains("查询身份号#")
        || compact.contains("查身份号#")
    {
        let Some(id) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：查询身份#身份号",
            };
        };
        // 「查询身份#1042#2」翻页；id 在第 1 段，页码在第 2 段
        return Command::QueryIdentity {
            id: id.to_string(),
            page: page_of(&p, 2),
        };
    }

    if compact.contains("查权限编号") {
        return Command::Permissions;
    }

    if compact.contains("添加部落#") || compact.contains("添加虫子#") {
        let (Some(tag), Some(name)) = (
            p.get(1).filter(|value| !value.is_empty()),
            text_part(raw, 2),
        ) else {
            return Command::Invalid {
                hint: "指令格式：添加部落#部落标签#部落名字",
            };
        };
        return Command::AddClan {
            tag: format!("#{}", tag.trim()),
            name,
            worm: compact.contains("添加虫子#"),
        };
    }

    if compact.contains("重新登记#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：重新登记#部落标签",
            };
        };
        return Command::ReRegister { tag: tag_of(&p, 1) };
    }

    if compact.contains("部落状态#") {
        let (Some(_), Some(state)) = (
            p.get(1).filter(|value| !value.is_empty()),
            p.get(2).filter(|value| !value.is_empty()),
        ) else {
            return Command::Invalid {
                hint: "指令格式：部落状态#部落标签#状态编号（0正常 1冻结 2寄生虫 3未加盟）",
            };
        };
        return Command::SetState {
            tag: tag_of(&p, 1),
            state: state.to_string(),
        };
    }

    if compact.contains("部落名字#") {
        let (Some(tag), Some(name)) = (
            p.get(1).filter(|value| !value.is_empty()),
            text_part(raw, 2),
        ) else {
            return Command::Invalid {
                hint: "指令格式：部落名字#部落标签#新部落名字",
            };
        };
        return Command::SetName {
            tag: format!("#{}", tag.trim()),
            name,
        };
    }

    if compact.contains("修改积分#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：修改积分#部落标签#偏移轮数#分数",
            };
        };
        return Command::AdjustScore {
            tag: tag_of(&p, 1),
            offset: p.get(2).filter(|v| !v.is_empty()).map(|v| v.to_string()),
            score: p.get(3).filter(|v| !v.is_empty()).map(|v| v.to_string()),
        };
    }

    if compact.contains("部落开战") {
        return Command::OpenBattle;
    }

    // 开战时间只能私聊获取。parse() 照常识别（单聊要用），
    // 群聊拦截放在 handlers::handle() 里做，和「登录」一致。
    if compact.contains("开战时间") {
        return Command::BattleTime;
    }

    if compact.contains("发布时间#") || compact.contains("发布40时间#") {
        let Some(time) = text_part(raw, 1) else {
            return Command::Invalid {
                hint: "指令格式：发布时间#2025/01/01 21:00:00",
            };
        };
        return Command::PublishTime {
            time: time.replace('：', ":"),
            is_40: compact.contains("发布40时间#"),
        };
    }

    if compact.contains("更新积分#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：更新积分#部落标签",
            };
        };
        return Command::RefreshScore { tag: tag_of(&p, 1) };
    }

    if compact.contains("逆转输赢#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：逆转输赢#部落标签#偏移轮数",
            };
        };
        return Command::Reverse {
            tag: tag_of(&p, 1),
            offset: p.get(2).filter(|v| !v.is_empty()).map(|v| v.to_string()),
        };
    }

    if compact.contains("逆转轮次#") {
        let (Some(_), Some(_)) = (
            p.get(1).filter(|value| !value.is_empty()),
            p.get(2).filter(|value| !value.is_empty()),
        ) else {
            return Command::Invalid {
                hint: "指令格式：逆转轮次#部落标签#轮次号",
            };
        };
        return Command::ReverseRound {
            tag: tag_of(&p, 1),
            round: p[2].trim().to_string(),
        };
    }

    if compact.contains("所有保赢") {
        return Command::AllTickets;
    }

    if compact.contains("加保赢#") {
        let (Some(_), Some(num)) = (
            p.get(1).filter(|value| !value.is_empty()),
            p.get(2).filter(|value| !value.is_empty()),
        ) else {
            return Command::Invalid {
                hint: "指令格式：加保赢#部落标签#次数",
            };
        };
        return Command::AddTicket {
            tag: tag_of(&p, 1),
            num: num.to_string(),
        };
    }

    if compact.contains("删保赢#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：删保赢#逆转券id",
            };
        };
        return Command::DeleteTicket {
            id: p[1].to_string(),
        };
    }

    if compact.contains("查保赢#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：查保赢#部落标签",
            };
        };
        return Command::QueryTicket { tag: tag_of(&p, 1) };
    }

    if compact.contains("删除管理#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：删除管理#身份号",
            };
        };
        return Command::RemoveAdmin {
            id: p[1].to_string(),
        };
    }

    if compact.contains("添加管理#") {
        let (Some(id), Some(name), Some(powers)) = (
            p.get(1).filter(|value| !value.is_empty()),
            text_part(raw, 2),
            p.get(3).filter(|value| !value.is_empty()),
        ) else {
            return Command::Invalid {
                hint: "指令格式：添加管理#身份号#名字#权限编号（多个用逗号隔开）",
            };
        };
        return Command::AddAdmin {
            id: id.to_string(),
            name,
            powers: powers.replace('，', ","),
        };
    }

    if compact.contains("联盟管理#") {
        let Some(_) = p.get(1).filter(|value| !value.is_empty()) else {
            return Command::Invalid {
                hint: "指令格式：联盟管理#联盟编号",
            };
        };
        return Command::ListAdmins {
            alliance: p[1].to_string(),
        };
    }

    if compact.contains("绑定联络员#") {
        let (Some(account_id), Some(tag)) = (
            p.get(1).filter(|value| !value.is_empty()),
            p.get(2).filter(|value| !value.is_empty()),
        ) else {
            return Command::Invalid {
                hint: "指令格式：绑定联络员#身份号#部落标签",
            };
        };
        return Command::AddContact {
            account_id: account_id.to_string(),
            tag: format!("#{}", tag.trim()),
        };
    }

    if compact.contains("删除联络员#") {
        let (Some(account_id), Some(tag)) = (
            p.get(1).filter(|value| !value.is_empty()),
            p.get(2).filter(|value| !value.is_empty()),
        ) else {
            return Command::Invalid {
                hint: "指令格式：删除联络员#身份号#部落标签",
            };
        };
        return Command::RemoveContact {
            account_id: account_id.to_string(),
            tag: format!("#{}", tag.trim()),
        };
    }

    if compact.contains("联盟转移#") {
        let (Some(_), Some(alliance)) = (
            p.get(1).filter(|value| !value.is_empty()),
            p.get(2).filter(|value| !value.is_empty()),
        ) else {
            return Command::Invalid {
                hint: "指令格式：联盟转移#部落标签#联盟编号",
            };
        };
        return Command::ChangeAlliance {
            tag: tag_of(&p, 1),
            alliance: alliance.to_string(),
        };
    }

    if compact.contains("平衡积分#") {
        let (Some(delta), Some(max)) = (
            p.get(1).filter(|value| !value.is_empty()),
            p.get(2).filter(|value| !value.is_empty()),
        ) else {
            return Command::Invalid {
                hint: "指令格式：平衡积分#积分变动#临界积分",
            };
        };
        return Command::BalanceScore {
            delta: delta.to_string(),
            max: max.to_string(),
        };
    }

    // 考试相关（开始考试 / 我选N）：考试模块未随数据迁移，新库没有题库表，
    // 也没有对应的后端接口——这条指令在当前系统里并不存在。
    // 按「不存在的指令不回复」的规则，它们落到下面的 Unknown，静默处理。

    Command::Unknown
}

/// 指令触发前缀表：用来把一条消息里连发的多条指令切开。
///
/// 用户连续点击部落标签 / 身份号链接时，QQ 会把多条指令用空格拼在同一条
/// 消息里（例如 `查询部落#ABC 查询部落#DEF`），机器人要逐条执行、逐条回复。
///
/// 切分点只认「前缀前面是空白」的位置：参数里出现的同名字样
/// （比如部落名就叫「我的身份」）不会被误当成新指令。
const COMMAND_PREFIXES: &[&str] = &[
    "部落对战#",
    "对战#",
    "查询部落#",
    "查部落#",
    "查询日记#",
    "查日记#",
    "查询身份#",
    "查身份#",
    "查询身份号#",
    "查身份号#",
    "我的身份",
    "我的部落",
    "查权限编号",
    "添加部落#",
    "添加虫子#",
    "重新登记#",
    "部落状态#",
    "部落名字#",
    "修改积分#",
    "部落开战",
    "开战时间",
    "发布时间#",
    "发布40时间#",
    "更新积分#",
    "逆转输赢#",
    "逆转轮次#",
    "所有保赢",
    "加保赢#",
    "删保赢#",
    "查保赢#",
    "删除管理#",
    "添加管理#",
    "联盟管理#",
    "绑定联络员#",
    "删除联络员#",
    "联盟转移#",
    "平衡积分#",
    "指令",
    "登录",
    "网站登录",
];

/// 切分点：前缀起点处，且该起点前面必须是非空白的分隔（空格 / 换行等）。
///
/// 返回字节偏移，与 `str::slice` 的下标一致。
fn cut_positions(raw: &str) -> Vec<usize> {
    let chars: Vec<(usize, char)> = raw.char_indices().collect();
    let mut cuts = Vec::new();
    let mut seen_content = false;
    let mut prev_blank = true;
    let mut index = 0;

    while index < chars.len() {
        let (pos, ch) = chars[index];
        if prev_blank {
            let rest = &raw[pos..];
            if let Some(prefix) = longest_prefix(rest) {
                // 第一个前缀是本条消息的起点，不算切分点
                if seen_content {
                    cuts.push(pos);
                }
                seen_content = true;
                index += prefix.chars().count();
                prev_blank = false;
                continue;
            }
        }
        if !ch.is_whitespace() {
            seen_content = true;
        }
        prev_blank = ch.is_whitespace();
        index += 1;
    }

    cuts
}

/// 命中最长的指令前缀（`查询身份号#` 与 `查询身份#` 同源，取最长才不会被抢先）
fn longest_prefix(text: &str) -> Option<&'static str> {
    let mut best: Option<&'static str> = None;
    for prefix in COMMAND_PREFIXES {
        if text.starts_with(prefix) && best.is_none_or(|current| prefix.len() > current.len()) {
            best = Some(prefix);
        }
    }
    best
}

/// 把一条消息按指令边界切成多段（每段保留原始空白，参数里的空格不能丢）
fn split_segments(raw: &str) -> Vec<String> {
    let cuts = cut_positions(raw);
    let mut segments = Vec::with_capacity(cuts.len() + 1);
    let mut start = 0;
    for cut in cuts {
        segments.push(raw[start..cut].to_string());
        start = cut;
    }
    segments.push(raw[start..].to_string());
    segments
}

/// 参数里允许出现空格的指令前缀。
///
/// 这些指令的最后一个参数是自由文本（部落名、开战时间、管理员名字），
/// 段尾多出来的空格属于参数本身，不能当成「后面的杂字」截掉。
const FREE_TEXT_PREFIXES: &[&str] = &[
    "添加部落#",
    "添加虫子#",
    "部落名字#",
    "发布时间#",
    "发布40时间#",
    "添加管理#",
];

/// 从一段里取指令本体：第一个空白分隔的词，加上后续属于参数的词。
///
/// QQ 文字链的预输入指令后面**固定带一个空格**，有两种补参方式：
/// 1. 本体参数已填、补的参数带 `#`（登记的对手标签 `部落对战#xxx #qwerty`）；
/// 2. 本体以 `#` 结尾、参数还空着，补的参数不带 `#`（查询 `查询部落# ABC`）。
///
/// 两种都要把参数接回指令（`compact` 会去掉中间空白）；遇到「空白 + 非 #」
/// 且本体参数已填时，仍当杂字截掉（如 `查询部落#ABC 谢谢`）。
fn command_token(trimmed: &str) -> String {
    let mut words = trimmed.split_whitespace();
    let mut out = String::new();
    if let Some(first) = words.next() {
        out.push_str(first);
    }
    for word in words {
        // 以 # 开头的词永远是参数（登记对手标签那种，`#qwerty`）
        if matches!(word.chars().next(), Some('#' | '＃' | '井')) {
            out.push_str(word);
            continue;
        }
        // 本体以 # 结尾 = 参数槽空着，紧跟的第一个非 # 词是用户补的参数
        if matches!(out.chars().last(), Some('#' | '＃' | '井')) {
            out.push_str(word);
            continue;
        }
        // 本体参数已填，非 # 词是段尾杂字，截掉
        break;
    }
    out
}

/// 解析一条消息里的**所有**指令。
///
/// 单条消息时与 `parse` 完全一致；连发多条时按指令边界切开，逐条解析。
///
/// 切分点只在「空白 + 指令前缀」处，因此参数里紧贴着分隔符的同名字样
/// （部落名就叫「我的身份」）不会被切开成两条指令。
///
/// 段尾多余的字（「查询部落#ABC 谢谢」里的「谢谢」）不参与解析：
/// 除自由文本指令外，每段只取第一个空白分隔的词，避免标签被拼成 `#ABC谢谢`。
///
/// 解析结果里可能夹着 `Unknown`（那段不是指令，比如夹在中间的闲聊），
/// 由调用方逐条过滤——一条闲聊不该把同一条消息里其它有效指令一起吞掉。
pub fn parse_all(raw: &str) -> Vec<Command> {
    split_segments(raw)
        .iter()
        .map(|segment| {
            let trimmed = segment.trim_start();
            if FREE_TEXT_PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
                parse(trimmed)
            } else {
                parse(&command_token(trimmed))
            }
        })
        .collect()
}

/// 菜单按钮：(按钮文字, 点击后发送的指令)。
///
/// 带参数的指令，按钮发 `指令名#` —— 命中解析分支后返回「指令格式：…」用法提示，
/// 用户照着补参数即可；裸参数指令（如部落开战、我的身份）发裸名直接执行。
/// 这样每个按钮点了都有响应，不会落到 `Unknown` 被静默忽略。

/// 主菜单的辅助类指令按钮：不属于管理/成员任一大类，直接挂在主菜单上。
/// (按钮文字, 点击后发送的指令, 说明)
pub const ASSIST_COMMANDS: &[(&str, &str, &str)] = &[
    ("网站登录", "登录", "私聊获取网站登录码"),
    ("我的身份", "我的身份", "查绑定身份与名下部落"),
];

/// 管理指令二级菜单的按钮（改动系统数据 / 查看管理信息）。
/// 说明沿用原图片菜单 `HELP` 表，逐字保留。
pub const ADMIN_COMMANDS: &[(&str, &str, &str)] = &[
    ("添加部落", "添加部落#", "登记新部落：添加部落#标签#名字"),
    ("添加虫子", "添加虫子#", "登记寄生虫：添加虫子#标签#名字"),
    (
        "重新登记",
        "重新登记#",
        "删除本轮登记后重登：重新登记#部落标签",
    ),
    (
        "部落状态",
        "部落状态#",
        "0正常 1冻结 2寄生虫 3未加盟：部落状态#标签#状态编号",
    ),
    ("部落名字", "部落名字#", "改部落名：部落名字#标签#新名字"),
    (
        "联盟转移",
        "联盟转移#",
        "换联盟并重算积分：联盟转移#标签#联盟编号",
    ),
    (
        "绑定联络员",
        "绑定联络员#",
        "给部落加联络员：绑定联络员#身份号#标签",
    ),
    (
        "删除联络员",
        "删除联络员#",
        "移除联络员：删除联络员#身份号#标签",
    ),
    ("部落开战", "部落开战", "开启下一轮"),
    ("发布时间", "发布时间#", "发布 50 时间：发布时间#时间"),
    ("发布40时间", "发布40时间#", "发布 40 时间：发布40时间#时间"),
    (
        "修改积分",
        "修改积分#",
        "单条记录积分修正：修改积分#标签#偏移轮数#分数",
    ),
    (
        "更新积分",
        "更新积分#",
        "按历史记录重算积分：更新积分#部落标签",
    ),
    (
        "逆转输赢",
        "逆转输赢#",
        "逆转一条对战结果：逆转输赢#标签#偏移轮数",
    ),
    (
        "逆转轮次",
        "逆转轮次#",
        "按轮次号逆转一条对战结果：逆转轮次#标签#轮次号",
    ),
    (
        "平衡积分",
        "平衡积分#",
        "批量抬高本联盟低分部落：平衡积分#积分变动#临界积分",
    ),
    ("加保赢", "加保赢#", "发逆转券：加保赢#部落标签#次数"),
    ("删保赢", "删保赢#", "删一张逆转券：删保赢#逆转券id"),
    (
        "添加管理",
        "添加管理#",
        "新增/修改管理员：添加管理#身份号#名字#权限",
    ),
    ("删除管理", "删除管理#", "取消管理员：删除管理#身份号"),
    (
        "联盟管理",
        "联盟管理#",
        "查某联盟的管理员：联盟管理#联盟编号",
    ),
    ("查权限编号", "查权限编号", "列出后台权限编号"),
];

/// 成员指令二级菜单的按钮（登记 + 日常查询）。
/// 说明沿用原图片菜单 `HELP` 表，逐字保留。
pub const MEMBER_COMMANDS: &[(&str, &str, &str)] = &[
    (
        "部落对战",
        "部落对战#",
        "登记本轮对战：部落对战#我方标签#对手标签",
    ),
    (
        "查询部落",
        "查询部落#",
        "查部落积分、联盟、联络员：查询部落#部落标签",
    ),
    ("查询日记", "查询日记#", "查对战日记图片：查询日记#部落标签#页码"),
    ("查询身份", "查询身份#", "查该身份号绑定的部落：查询身份#身份号"),
    ("开战时间", "开战时间", "查当前轮次与比大小"),
    ("所有保赢", "所有保赢", "查未使用的逆转券"),
    ("查保赢", "查保赢#", "查某部落的逆转券：查保赢#部落标签"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn c(text: &str) -> String {
        compact(text)
    }

    #[test]
    fn normalizes_whitespace_and_fullwidth_hash() {
        assert_eq!(c("部落对战＃ ABC ＃ DEF"), "部落对战#ABC#DEF");
        assert_eq!(c("部落对战井 ABC"), "部落对战#ABC");
        assert_eq!(c(" 我的身份 "), "我的身份");
    }

    #[test]
    fn parses_identity_query_by_account_id() {
        assert_eq!(
            parse("查询身份#5525"),
            Command::QueryIdentity {
                id: "5525".into(),
                page: None
            }
        );
        // 短别名与全角分隔符、空格都要能识别
        assert_eq!(
            parse(" 查身份井 5525 "),
            Command::QueryIdentity {
                id: "5525".into(),
                page: None
            }
        );
        assert_eq!(
            parse("查询身份号#5525"),
            Command::QueryIdentity {
                id: "5525".into(),
                page: None
            }
        );
        // 带页码翻页
        assert_eq!(
            parse("查询身份#5525#2"),
            Command::QueryIdentity {
                id: "5525".into(),
                page: Some(2)
            }
        );
        // 不带身份号给用法提示，不能落到「不存在的指令」被静默掉
        assert!(matches!(parse("查询身份#"), Command::Invalid { .. }));
        // 不能抢走「我的身份」
        assert_eq!(parse("我的身份"), Command::Me { page: None });
    }

    #[test]
    fn parses_page_number_for_identity_lists() {
        // 我的身份翻页
        assert_eq!(parse("我的身份#2"), Command::Me { page: Some(2) });
        assert_eq!(parse("我的部落#5"), Command::Me { page: Some(5) });
        // 非法页码一律当第一页
        assert_eq!(parse("我的身份#0"), Command::Me { page: None });
        assert_eq!(parse("我的身份#abc"), Command::Me { page: None });
        assert_eq!(parse("查询身份#5525#0"), Command::QueryIdentity { id: "5525".into(), page: None });
    }

    #[test]
    fn parses_login_only_on_exact_word() {
        assert_eq!(parse("登录"), Command::Login);
        assert_eq!(parse(" 登录码 "), Command::Login);
        assert_eq!(parse("网站登录"), Command::Login);
        // 只认整条「登录」，不能被更长的话抢走，也不该抢别的指令
        assert_eq!(parse("登录一下给个码"), Command::Unknown);
        assert_eq!(parse("我的身份"), Command::Me { page: None });
        assert_eq!(parse("指令"), Command::Menu);
    }

    #[test]
    fn parses_menu_submenus_without_being_swallowed_by_main_menu() {
        // 二级菜单都含「指令」二字，必须排在 contains("指令") 之前解析
        assert_eq!(parse("管理指令"), Command::AdminMenu);
        assert_eq!(parse("成员指令"), Command::MemberMenu);
        assert_eq!(parse("指令"), Command::Menu);
        // 带空白也能识别
        assert_eq!(parse(" 管理指令 "), Command::AdminMenu);
    }

    #[test]
    fn parses_battle_with_and_without_opponent() {
        assert_eq!(
            parse("部落对战#ABC#DEF"),
            Command::Register {
                tag: "#ABC".into(),
                opponent: Some("#DEF".into())
            }
        );
        assert_eq!(
            parse("对战#ABC"),
            Command::Register {
                tag: "#ABC".into(),
                opponent: None
            }
        );
    }

    #[test]
    fn keeps_spaces_in_clan_name() {
        assert_eq!(
            parse("添加部落#ABC#My Clan"),
            Command::AddClan {
                tag: "#ABC".into(),
                name: "My Clan".into(),
                worm: false
            }
        );
    }

    #[test]
    fn detects_worm_variant() {
        match parse("添加虫子#ABC#寄生虫部落") {
            Command::AddClan { worm, .. } => assert!(worm),
            other => panic!("期望 AddClan，实际 {other:?}"),
        }
    }

    #[test]
    fn precedence_matches_legacy_order() {
        // 「发布40时间#」不能被「发布时间#」先吃掉
        match parse("发布40时间#21:00") {
            Command::PublishTime { is_40, .. } => assert!(is_40),
            other => panic!("期望 PublishTime，实际 {other:?}"),
        }
        // 「所有保赢」是独立指令，不是「加保赢」
        assert_eq!(parse("所有保赢"), Command::AllTickets);
        // 「更新积分#」与「修改积分#」不互相干扰
        assert!(matches!(
            parse("更新积分#ABC"),
            Command::RefreshScore { .. }
        ));
        assert!(matches!(
            parse("修改积分#ABC#1#2"),
            Command::AdjustScore { .. }
        ));
        // 开战时间照常解析，群聊拦截在 handlers::handle()（仅私聊可用）
        assert_eq!(parse("开战时间"), Command::BattleTime);
    }

    #[test]
    fn score_command_defaults_are_optional() {
        assert_eq!(
            parse("修改积分#ABC"),
            Command::AdjustScore {
                tag: "#ABC".into(),
                offset: None,
                score: None
            }
        );
    }

    #[test]
    fn reverse_round_parses_tag_and_round() {
        assert_eq!(
            parse("逆转轮次#ABC#20261228"),
            Command::ReverseRound {
                tag: "#ABC".into(),
                round: "20261228".into()
            }
        );
        // 与「逆转输赢#」互不干扰
        assert_eq!(
            parse("逆转输赢#ABC#1"),
            Command::Reverse {
                tag: "#ABC".into(),
                offset: Some("1".into())
            }
        );
        assert!(matches!(parse("逆转轮次#ABC"), Command::Invalid { .. }));
    }

    #[test]
    fn admin_powers_accept_chinese_comma() {
        assert_eq!(
            parse("添加管理#12#张三#1，2，3"),
            Command::AddAdmin {
                id: "12".into(),
                name: "张三".into(),
                powers: "1,2,3".into()
            }
        );
    }

    #[test]
    fn missing_arguments_gives_usage_hint() {
        // 光有前缀没有标签：给用法，而不是「程序错误」
        assert!(matches!(parse("部落对战#"), Command::Invalid { .. }));
        // 完全没有分隔符时走兜底话术，与旧版一致
        assert_eq!(parse("部落对战"), Command::Unknown);
    }

    #[test]
    fn unknown_text_falls_back() {
        assert_eq!(parse("你好"), Command::Unknown);
    }

    /// 考试模块未迁移，「开始考试 / 我选N」在当前系统里并不存在，
    /// 应当落到 Unknown（静默不回复），而不是回一句「暂不可用」。
    #[test]
    fn exam_commands_are_absent() {
        assert_eq!(parse("开始考试"), Command::Unknown);
        assert_eq!(parse("开始考试#123"), Command::Unknown);
        assert_eq!(parse("我选2"), Command::Unknown);
    }

    /// 旧机器人的「绑定小程序# / 解绑小程序」随微信小程序渠道一起下线，
    /// 在当前系统里同样不存在，静默处理。
    #[test]
    fn removed_miniprogram_commands_are_absent() {
        assert_eq!(parse("绑定小程序#abc"), Command::Unknown);
        assert_eq!(parse("解绑小程序"), Command::Unknown);
    }

    /// 一条消息里只有一条指令时，结果与 `parse` 完全一致。
    #[test]
    fn parse_all_matches_parse_for_single_command() {
        for text in [
            "查询部落#ABC",
            "查询身份#1042",
            "我的身份",
            "添加部落#ABC#My Clan",
            "指令",
            "你好",
        ] {
            assert_eq!(
                parse_all(text),
                vec![parse(text)],
                "单条指令解析不一致：{text}"
            );
        }
    }

    /// 连点两个标签后 QQ 会拼成一条消息（多条指令用空格隔开），
    /// 必须切开成多条、逐条解析——旧实现会把它们挤成一条、标签算错。
    #[test]
    fn parse_all_splits_space_separated_commands() {
        assert_eq!(
            parse_all("查询部落#ABC 查询部落#DEF"),
            vec![
                Command::ClanInfo { tag: "#ABC".into() },
                Command::ClanInfo { tag: "#DEF".into() },
            ]
        );
        assert_eq!(
            parse_all("查询部落#ABC 查询身份#1042"),
            vec![
                Command::ClanInfo { tag: "#ABC".into() },
                Command::QueryIdentity {
                    id: "1042".into(),
                    page: None
                },
            ]
        );
        assert_eq!(parse_all("查询部落#ABC 查询部落#DEF 查询部落#GHI").len(), 3);
    }

    /// 状态按钮发出来的指令（部落状态#标签#编号）连点时也要各自切开：
    /// 每条指令本身含两个 #，不能被切成一个标签+杂字。
    #[test]
    fn parse_all_splits_state_button_commands() {
        assert_eq!(
            parse_all("部落状态#ABC#1 部落状态#ABC#2 部落状态#ABC#0"),
            vec![
                Command::SetState {
                    tag: "#ABC".into(),
                    state: "1".into()
                },
                Command::SetState {
                    tag: "#ABC".into(),
                    state: "2".into()
                },
                Command::SetState {
                    tag: "#ABC".into(),
                    state: "0".into()
                },
            ]
        );
    }

    /// 标签不能被下一条指令的字吃掉：旧实现 `compact()` 去掉所有空白后
    /// 得到 `查询部落#ABC查询部落#DEF`，标签会算成 `#ABC查询部落`。
    #[test]
    fn parse_all_keeps_tags_separate() {
        let commands = parse_all("查询部落#ABC 查询部落#DEF");
        match &commands[0] {
            Command::ClanInfo { tag } => assert_eq!(tag, "#ABC"),
            other => panic!("期望 ClanInfo，实际 {other:?}"),
        }
        match &commands[1] {
            Command::ClanInfo { tag } => assert_eq!(tag, "#DEF"),
            other => panic!("期望 ClanInfo，实际 {other:?}"),
        }
    }

    /// 参数里的空格不能被切分截断：部落名是自由文本。
    #[test]
    fn parse_all_keeps_spaces_in_text_arguments() {
        assert_eq!(
            parse_all("添加部落#ABC#My Clan 查询部落#DEF"),
            vec![
                Command::AddClan {
                    tag: "#ABC".into(),
                    name: "My Clan".into(),
                    worm: false
                },
                Command::ClanInfo { tag: "#DEF".into() },
            ]
        );
    }

    /// 段尾多余的字不参与解析，避免标签被拼成 `#ABC谢谢`。
    #[test]
    fn parse_all_ignores_trailing_words() {
        assert_eq!(
            parse_all("查询部落#ABC 谢谢"),
            vec![Command::ClanInfo { tag: "#ABC".into() }]
        );
    }

    /// 夹在中间的闲聊单独成一条（Unknown），由调用方逐条过滤，
    /// 不能让它把同一条消息里的有效指令一起吞掉。
    #[test]
    fn parse_all_keeps_unknown_segments_separate() {
        let commands = parse_all("你好 查询部落#ABC");
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0], Command::Unknown);
        assert_eq!(commands[1], Command::ClanInfo { tag: "#ABC".into() });
    }

    /// 预输入「部落对战#我方标签」后 QQ 固定带一个空格，用户补对手标签
    /// 发成「部落对战#xxx #qwerty」。`#qwerty` 必须被认成对手标签，
    /// 不能被当成段尾杂字砍掉——否则对手丢失、登记失败。
    #[test]
    fn parse_all_keeps_opponent_tag_after_space() {
        assert_eq!(
            parse_all("部落对战#ABC #DEF"),
            vec![Command::Register {
                tag: "#ABC".into(),
                opponent: Some("#DEF".into())
            }]
        );
        // 多个空格也没问题
        assert_eq!(
            parse_all("部落对战#ABC   #DEF"),
            vec![Command::Register {
                tag: "#ABC".into(),
                opponent: Some("#DEF".into())
            }]
        );
        // 全角 # / 井 归一
        assert_eq!(
            parse_all("部落对战#ABC ＃DEF"),
            vec![Command::Register {
                tag: "#ABC".into(),
                opponent: Some("#DEF".into())
            }]
        );
    }

    /// 只有我方标签、没有对手（用户预输入后没填就发）：opponent 为空，
    /// 交给后端按本盟匹配，不能报错。段尾的普通杂字仍要截掉。
    #[test]
    fn parse_all_trims_trailing_words_but_keeps_hash_args() {
        // 没有对手标签 → opponent=None，后面跟的「谢谢」是杂字
        assert_eq!(
            parse_all("部落对战#ABC 谢谢"),
            vec![Command::Register {
                tag: "#ABC".into(),
                opponent: None
            }]
        );
        // 有对手 + 尾部杂字 → 对手保留，杂字截掉
        assert_eq!(
            parse_all("部落对战#ABC #DEF 谢谢"),
            vec![Command::Register {
                tag: "#ABC".into(),
                opponent: Some("#DEF".into())
            }]
        );
    }

    /// 查询类指令的预输入是「查询部落#」（本体带 #、参数空），系统强制加空格后
    /// 用户补的参数不带 #（如「查询部落# ABC」）。这个参数必须接回指令，
    /// 不能被当成段尾杂字砍掉——否则标签丢失，查询退化成用法提示。
    #[test]
    fn parse_all_keeps_query_arg_after_prefill_space() {
        assert_eq!(
            parse_all("查询部落# ABC"),
            vec![Command::ClanInfo { tag: "#ABC".into() }]
        );
        assert_eq!(
            parse_all("查询身份# 1042"),
            vec![Command::QueryIdentity {
                id: "1042".into(),
                page: None
            }]
        );
        // 多个空格也认
        assert_eq!(
            parse_all("查询部落#   ABC"),
            vec![Command::ClanInfo { tag: "#ABC".into() }]
        );
        // 参数补上后，再跟的杂字不能串进标签
        assert_eq!(
            parse_all("查询部落# ABC 谢谢"),
            vec![Command::ClanInfo { tag: "#ABC".into() }]
        );
        // 预输入后没补参数就发 → 仍是用法提示，不误判
        assert!(matches!(
            parse_all("查询部落# ")[0],
            Command::Invalid { .. }
        ));
    }
}
