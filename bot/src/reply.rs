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
}

impl Button {
    pub fn new(label: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            command: command.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Reply {
    /// markdown 文本，可挂载官方消息按钮（仅 markdown 消息支持 keyboard）
    Text {
        content: String,
        buttons: Vec<Button>,
    },
    /// 机器人本地生成的 PNG 字节，走 QQ 富媒体二进制直传
    Image(Vec<u8>),
}

impl Reply {
    pub fn text(content: impl Into<String>) -> Self {
        Self::Text {
            content: content.into(),
            buttons: Vec::new(),
        }
    }

    /// 带按钮的 markdown 文本
    pub fn with_buttons(content: impl Into<String>, buttons: Vec<Button>) -> Self {
        Self::Text {
            content: content.into(),
            buttons,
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

    /// 官方 `keyboard` 字段：一行按钮，无按钮时返回 None（payload 与原来完全一致）。
    ///
    /// `enter` 仅单聊可用（官方限制）：单聊点击直接发送指令，群聊点击后指令进输入框。
    /// `permission.type=2` = 所有人可点。
    pub fn keyboard(&self, is_group: bool) -> Option<Value> {
        let buttons = match self {
            Reply::Text { buttons, .. } => buttons,
            Reply::Image(_) => return None,
        };
        if buttons.is_empty() {
            return None;
        }

        let row: Vec<Value> = buttons
            .iter()
            .enumerate()
            .map(|(index, button)| {
                let mut action = json!({
                    "type": 2,
                    "permission": { "type": 2 },
                    "data": button.command,
                    "unsupport_tips": format!("请手动发送：{}", button.command),
                    "reply": false,
                });
                if !is_group {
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

        Some(json!({ "content": { "rows": [{ "buttons": row }] } }))
    }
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
