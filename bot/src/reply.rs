//! 回复内容与排版。
//!
//! 文本回复统一走 QQ 官方 markdown 消息（msg_type=2），内容原样发送，
//! 不再额外加成功横幅、分割线、落款或块引用装饰。
//! 发送层若被平台拒绝 markdown（无权限等），自动降级为纯文本，见 `qq::Api::send_markdown`。

use serde_json::{json, Value};

/// QQ markdown 消息按钮：点击后把 `command` 作为指令发出（action.type=2）。
#[derive(Debug, Clone)]
pub struct Button {
    pub label: String,
    pub command: String,
    /// 单聊点击是否直接发送。
    ///
    /// 只有**无参指令**（点下去就该执行的）才为 true；
    /// 带参指令必须为 false：点击只把指令填入输入框，
    /// 用户输入完参数再自行发送，避免发出 `添加部落#` 这种半截指令。
    pub direct: bool,
}

impl Button {
    /// 无参指令按钮：单聊点击直接发送
    pub fn new(label: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            command: command.into(),
            direct: true,
        }
    }

    /// 带参指令按钮：点击只把指令填入输入框，不直接发送。
    /// 菜单已改用正文文字链，此构造器暂未被生产代码调用，保留供「只填不发」场景使用。
    #[allow(dead_code)]
    pub fn fill(label: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            command: command.into(),
            direct: false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Reply {
    /// markdown 文本，可挂载官方消息按钮（仅 markdown 消息支持 keyboard）
    Text {
        content: String,
        buttons: Vec<Button>,
        /// 每排按钮数，默认 5（平台每排上限）；主菜单设为 2 实现 2×2 排布
        per_row: usize,
    },
    /// 机器人本地生成的 PNG 字节，走 QQ 富媒体二进制直传
    Image(Vec<u8>),
}

impl Reply {
    pub fn text(content: impl Into<String>) -> Self {
        Self::Text {
            content: content.into(),
            buttons: Vec::new(),
            per_row: 5,
        }
    }

    /// 带按钮的 markdown 文本，每排默认 5 个
    pub fn with_buttons(content: impl Into<String>, buttons: Vec<Button>) -> Self {
        Self::with_buttons_per_row(content, buttons, 5)
    }

    /// 带按钮且指定每排数量（主菜单用 2 实现 2×2 排布，不影响其他回复）
    pub fn with_buttons_per_row(
        content: impl Into<String>,
        buttons: Vec<Button>,
        per_row: usize,
    ) -> Self {
        Self::Text {
            content: content.into(),
            buttons,
            per_row: per_row.clamp(1, 5),
        }
    }

    /// 图片：本地生成的 PNG 字节
    pub fn image(bytes: Vec<u8>) -> Self {
        Self::Image(bytes)
    }

    /// 渲染成最终发送的 markdown 文本。群聊比单聊多一个前置换行，与旧实现一致。
    pub fn render(&self, is_group: bool) -> Option<String> {
        match self {
            Reply::Text { content, .. } => {
                let body = content.trim();
                if body.is_empty() {
                    return None;
                }
                Some(if is_group {
                    format!("\n{body}")
                } else {
                    body.to_string()
                })
            }
            Reply::Image(_) => None,
        }
    }

    /// 取出图片字节供发送出口使用（文本回复返回 None）
    pub fn image_bytes(&self) -> Option<Vec<u8>> {
        match self {
            Reply::Image(bytes) => Some(bytes.clone()),
            _ => None,
        }
    }

    /// 官方 `keyboard` 字段：默认每排 5 个、最多 5 排（合计 25 个按钮）。
    ///
    /// 每排数量由 `Reply::with_buttons_per_row` 指定（主菜单用 2 实现 2×2），
    /// 其余回复保持默认 5。这是平台硬上限；超过 25 个的指令不该再塞按钮，
    /// 要改用正文文字链（`cmd_link` 不受此限制）。这里用 debug_assert 让测试立刻暴露配置错误。
    /// `enter` 仅单聊可用（官方限制）：只有无参指令（`direct=true`）才直接发送；
    /// 带参指令点了只把指令填进输入框，用户补完参数再发。
    /// `permission.type=2` = 所有人可点。
    pub fn keyboard(&self, is_group: bool) -> Option<Value> {
        const MAX_BUTTONS: usize = 25;

        let (buttons, per_row) = match self {
            Reply::Text {
                buttons, per_row, ..
            } => (buttons, *per_row),
            Reply::Image(_) => return None,
        };
        if buttons.is_empty() {
            return None;
        }
        debug_assert!(
            buttons.len() <= MAX_BUTTONS,
            "keyboard 最多 5 排、每排 5 个（25 个按钮），当前 {} 个；超出请改用文字链",
            buttons.len()
        );

        let rows: Vec<Value> = buttons
            .iter()
            .take(MAX_BUTTONS)
            .collect::<Vec<_>>()
            .chunks(per_row)
            .enumerate()
            .map(|(row_index, chunk)| {
                let row: Vec<Value> = chunk
                    .iter()
                    .enumerate()
                    .map(|(col_index, button)| {
                        let index = row_index * per_row + col_index;
                        let mut action = json!({
                            "type": 2,
                            "permission": { "type": 2 },
                            "data": button.command,
                            "unsupport_tips": format!("请手动发送：{}", button.command),
                            "reply": false,
                        });
                        // 带参指令只填输入框，不直接发；无参指令单聊直接发送
                        if !is_group && button.direct {
                            action["enter"] = json!(true);
                        }
                        json!({
                            "id": (index + 1).to_string(),
                            "render_data": {
                                "label": button.label,
                                "visited_label": button.label,
                                "style": 1,
                            },
                            "action": action,
                        })
                    })
                    .collect();
                json!({ "buttons": row })
            })
            .collect();

        Some(json!({ "content": { "rows": rows } }))
    }
}

/// 生成 QQ markdown「文字链」：嵌在正文里的可点击蓝字，点击即发 `command`。
///
/// 与底部 keyboard 按钮不同，文字链可以出现在正文任意位置（例如部落列表每一行），
/// 且不受「每行 5 个、最多 5 行、合计 25 个」的数量限制。
/// 统一用 `qqbot-cmd-input`：点击把指令填入输入框，用户再发。
/// （`qqbot-cmd-enter` 虽然能直接发送，但不支持 `show` 外显文字，平台实测报错；
///  `show` 是本项目的硬需求，故不再使用 enter。）
///
/// `text` 是点击后发送的指令，官方要求 urlencode：`#` 转成 `%23`，否则会被 markdown
/// 当标题；中文按官方示例在属性值里可直接写，原样保留，避免客户端不解码时把指令
/// 发成乱码。
///
/// `show` 是用户在消息里看到的可点击文字（本次是部落标签本身，如 `#8VYJ08JR`）。
/// 这里刻意**不**编码 `#`：客户端若不解码，`%23` 会原样显示成 `%238VYJ08JR`；
/// 原样写则解码与否都显示 `#8VYJ08JR`。只转义会破坏 XML 属性语法的字符。
/// QQ 文字链：统一用 `qqbot-cmd-input`。
///
/// `qqbot-cmd-enter` 不支持 `show` 属性（平台实测报错），只有 `input` 支持；
/// 而 `show`（外显文字）是本项目的硬需求，所以单聊/群聊一律用 `input`。
/// `is_group` 保留是为了不动所有调用点。
pub fn cmd_link(command: &str, show: &str, _is_group: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(command.len());
    for ch in command.chars() {
        let keep = ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~');
        if keep {
            encoded.push(ch);
        } else {
            // 非 ASCII 字符（中文）原样保留；ASCII 特殊字符做百分号编码
            if ch.is_ascii() {
                let byte = ch as u8;
                encoded.push('%');
                encoded.push(HEX[(byte >> 4) as usize] as char);
                encoded.push(HEX[(byte & 0x0F) as usize] as char);
            } else {
                encoded.push(ch);
            }
        }
    }
    let shown = show
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    format!("<qqbot-cmd-input text=\"{encoded}\" show=\"{shown}\" />")
}

/// 去掉正文里的 QQ 文字链标签，保留用户看到的 `show` 文字。
///
/// 用于降级重试：平台拒绝带文字链的 markdown 时，去掉文字链后至少能把
/// 标题、加粗、分割线的排版正常发出去，不至于整条掉到纯文本。
pub fn strip_cmd_links(markdown: &str) -> String {
    let mut text = markdown.to_string();
    while let Some(start) = text.find("<qqbot-cmd-") {
        let Some(end_rel) = text[start..].find("/>") else {
            break;
        };
        let end = start + end_rel + 2;
        let tag = text[start..end].to_string();
        let show = attr(&tag, "show").map(unescape_attr).unwrap_or_default();
        text.replace_range(start..end, &show);
    }
    text
}

/// 把 markdown 正文转成可读纯文本，仅在平台连 markdown 都拒绝时兜底。
///
/// 绝不把 `##` / `**` / `<qqbot-cmd-*>` 这类源码原样发给用户——
/// 那正是「回复的是 markdown 源码」现象的直接原因。
pub fn to_plain_text(markdown: &str) -> String {
    let mut lines = Vec::new();
    for raw in strip_cmd_links(markdown).lines() {
        let mut line = raw.trim_start();
        // markdown 标题：# / ## / ### 后跟空格
        if let Some(rest) = line.strip_prefix("### ") {
            line = rest;
        } else if let Some(rest) = line.strip_prefix("## ") {
            line = rest;
        } else if let Some(rest) = line.strip_prefix("# ") {
            line = rest;
        }
        // QQ 的水平分割线是 ***；标准 markdown 的 --- 也一并处理
        if matches!(line.trim(), "***" | "---" | "___") {
            lines.push("———".to_string());
            continue;
        }
        if let Some(rest) = line.strip_prefix("> ") {
            line = rest;
        }
        let line = line.replace("**", "").replace("__", "").replace("~~", "");
        lines.push(line);
    }
    lines.join("\n")
}

/// 取 XML 风格属性的值（只处理 `name="..."`）
fn attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let from = tag.find(&needle)? + needle.len();
    let to = from + tag[from..].find('"')?;
    Some(tag[from..to].to_string())
}

/// 反转义 `cmd_link` 的 show 里转义过的字符
fn unescape_attr(text: String) -> String {
    text.replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// 在渲染完成的文本末尾追加测试标识（独立一行）。
/// 正文排版一个字符都不动；`tag` 为 None 时原样返回。
pub fn with_test_tag(rendered: String, tag: Option<&str>) -> String {
    match tag {
        Some(tag) if !tag.is_empty() => format!("{rendered}\n{tag}"),
        _ => rendered,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_off_keeps_rendered_text_verbatim() {
        let rendered = Reply::text("『#ABC』更新成功~").render(true).unwrap();
        assert_eq!(with_test_tag(rendered.clone(), None), rendered);
        assert_eq!(with_test_tag(rendered.clone(), Some("")), rendered);
    }

    #[test]
    fn tag_on_only_appends_one_line() {
        let rendered = Reply::text("『#ABC』更新成功~").render(true).unwrap();
        let tagged = with_test_tag(rendered.clone(), Some("【测试】"));
        assert!(tagged.starts_with(&rendered), "正文前缀被改动");
        assert_eq!(tagged, format!("{rendered}\n【测试】"));
    }

    #[test]
    fn text_reply_passes_through() {
        let rendered = Reply::text("## 部落信息\n**标签**：#ABC")
            .render(false)
            .unwrap();
        assert_eq!(rendered, "## 部落信息\n**标签**：#ABC");

        let multi = Reply::text("用法：xxx\n说明：yyy").render(true).unwrap();
        assert_eq!(multi, "\n用法：xxx\n说明：yyy");
    }

    #[test]
    fn empty_text_renders_nothing() {
        assert!(Reply::text("  \n").render(false).is_none());
    }

    #[test]
    fn keyboard_per_row_controls_layout_without_affecting_default() {
        let buttons: Vec<Button> = (1..=4)
            .map(|i| Button::new(format!("指令{i}"), format!("指令{i}")))
            .collect();

        // 主菜单：每排 2 个 → 2×2
        let menu = Reply::with_buttons_per_row("正文", buttons.clone(), 2);
        let kb = menu.keyboard(false).unwrap();
        let rows = kb["content"]["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "每排 2 个应排成 2 排");
        for row in rows {
            assert_eq!(row["buttons"].as_array().unwrap().len(), 2);
        }

        // 默认仍是每排 5 个：同样 4 个按钮排 1 排（不影响状态按钮等）
        let default_kb = Reply::with_buttons("正文", buttons)
            .keyboard(false)
            .unwrap();
        assert_eq!(
            default_kb["content"]["rows"].as_array().unwrap().len(),
            1,
            "默认每排 5 个，4 个按钮应在同一排"
        );
    }

    #[test]
    fn keyboard_builds_two_command_buttons() {
        assert!(Reply::text("正文").keyboard(false).is_none(), "无按钮不该带 keyboard");

        let reply = Reply::with_buttons(
            "## 部落对战",
            vec![
                Button::new("查我方部落", "查询部落#ABC"),
                Button::new("查对方部落", "查询部落#DEF"),
            ],
        );
        let single = reply.keyboard(false).unwrap();
        let buttons = single["content"]["rows"][0]["buttons"].as_array().unwrap();
        assert_eq!(buttons.len(), 2);
        assert_eq!(buttons[0]["render_data"]["label"], "查我方部落");
        assert_eq!(buttons[0]["action"]["type"], 2);
        assert_eq!(buttons[0]["action"]["data"], "查询部落#ABC");
        assert_eq!(buttons[0]["action"]["permission"]["type"], 2);
        assert_eq!(buttons[0]["action"]["enter"], true, "单聊应自动发送指令");
        assert_eq!(buttons[1]["action"]["data"], "查询部落#DEF");

        let group = reply.keyboard(true).unwrap();
        let group_buttons = &group["content"]["rows"][0]["buttons"][0];
        assert!(group_buttons["action"].get("enter").is_none(), "群聊不能带 enter");
    }

    /// 平台拒绝 markdown 时的兜底文本必须可读：
    /// 不能出现 `##`、`**`、`<qqbot-cmd-*>` 这类源码标记，
    /// 同时文字链的 show 文字（用户原本看到的标签/登记）必须保留。
    #[test]
    fn plain_text_fallback_strips_markdown_but_keeps_visible_words() {
        let md = concat!(
            "## 身份号：42\n\n",
            "***\n\n",
            "**部落甲**\n",
            "<qqbot-cmd-input text=\"查询部落%23AAA111\" show=\"#AAA111\" /> | 正常 | 橘盟互刷\n",
            "<qqbot-cmd-input text=\"部落对战%23AAA111\" show=\"登记\" />\n\n",
            "点击标签查询部落"
        );
        let plain = to_plain_text(md);

        assert!(!plain.contains("##"), "标题标记泄漏：{plain}");
        assert!(!plain.contains("**"), "加粗标记泄漏：{plain}");
        assert!(!plain.contains("<qqbot-cmd-"), "文字链标签泄漏：{plain}");
        assert!(!plain.contains("%23"), "编码后的指令泄漏：{plain}");
        assert!(plain.contains("身份号：42"), "标题正文丢失：{plain}");
        assert!(plain.contains("部落甲"), "部落名丢失：{plain}");
        assert!(
            plain.contains("#AAA111 | 正常 | 橘盟互刷"),
            "文字链 show 未保留：{plain}"
        );
        assert!(plain.contains("登记"), "登记链 show 未保留：{plain}");
    }

    #[test]
    fn cmd_link_encodes_command_and_always_uses_input() {
        // enter 不支持 show，单聊/群聊一律用 input
        let single = cmd_link("查询部落#8VYJ08JR", "查询", false);
        assert_eq!(
            single,
            "<qqbot-cmd-input text=\"查询部落%238VYJ08JR\" show=\"查询\" />"
        );
        let group = cmd_link("查询部落#8VYJ08JR", "查询", true);
        assert_eq!(
            group,
            "<qqbot-cmd-input text=\"查询部落%238VYJ08JR\" show=\"查询\" />"
        );
        // # 编码成 %23；中文原样保留，字母数字与 -_.~ 保持原样
        let page = cmd_link("查询身份#1042#2", "下一页", false);
        assert_eq!(
            page,
            "<qqbot-cmd-input text=\"查询身份%231042%232\" show=\"下一页\" />"
        );
    }

    /// show 是用户看到的可点击文字：标签里的 # 必须原样保留，
    /// 只编码会破坏 XML 属性语法的字符（客户端若不解码，%23 会显示成 %23）。
    #[test]
    fn cmd_link_show_keeps_hash_verbatim_and_escapes_markup() {
        let link = cmd_link("查询部落#8VYJ08JR", "#8VYJ08JR", false);
        assert_eq!(
            link,
            "<qqbot-cmd-input text=\"查询部落%238VYJ08JR\" show=\"#8VYJ08JR\" />"
        );
        assert!(!link.contains("%238VYJ08JR\" />"), "show 里的 # 不该被编码");

        let escaped = cmd_link("查询部落#ABC", "a&b<c>d\"e", false);
        assert_eq!(
            escaped,
            "<qqbot-cmd-input text=\"查询部落%23ABC\" show=\"a&amp;b&lt;c&gt;d&quot;e\" />"
        );
    }

    #[test]
    fn keyboard_wraps_every_five_buttons_and_ids_stay_unique() {
        let buttons: Vec<Button> = (1..=10)
            .map(|i| Button::fill("查询部落", format!("查询部落#TAG{i:03}")))
            .collect();
        let kb = Reply::with_buttons("正文", buttons)
            .keyboard(false)
            .unwrap();
        let rows = kb["content"]["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "10 个按钮排 2 排");
        assert_eq!(rows[0]["buttons"].as_array().unwrap().len(), 5);
        assert_eq!(rows[1]["buttons"].as_array().unwrap().len(), 5);

        let mut ids = Vec::new();
        for row in rows {
            for button in row["buttons"].as_array().unwrap() {
                ids.push(button["id"].as_str().unwrap().to_string());
                assert_eq!(button["render_data"]["label"], "查询部落");
                assert!(
                    button["action"].get("enter").is_none(),
                    "带参按钮不该直接发"
                );
            }
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 10, "按钮 id 跨行不能重复");
    }

    #[test]
    fn fill_button_only_prefills_input_in_single_chat() {
        let reply = Reply::with_buttons("正文", vec![Button::fill("添加部落", "添加部落#")]);
        let kb = reply.keyboard(false).unwrap();
        let action = &kb["content"]["rows"][0]["buttons"][0]["action"];
        assert_eq!(action["data"], "添加部落#");
        assert!(
            action.get("enter").is_none(),
            "带参按钮单聊只填输入框，不直接发"
        );
    }
}

/// 安全取 JSON 字段：字符串/数字/布尔都转成文本，缺失返回空串。
///
/// 旧代码直接下标取值，字段缺失就是 KeyError → 「程序错误~」；
/// 这里改成容错，宁可少显示一行也不要整条指令失败。
pub fn piece(value: &Value, pointer: &str) -> String {
    match value.pointer(pointer) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// 取字段，空值用默认值兜底
pub fn piece_or(value: &Value, pointer: &str, fallback: &str) -> String {
    let text = piece(value, pointer);
    if text.is_empty() {
        fallback.to_string()
    } else {
        text
    }
}
