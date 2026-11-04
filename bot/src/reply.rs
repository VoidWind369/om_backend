//! 回复内容与排版。
//!
//! 文本回复统一走 QQ 官方 markdown 消息（msg_type=2），按内容分三类排版：
//! - 成功类：`## 成功` 标题 + 分割线 + 字段明细 + 落款；
//! - 查询/列表类：内容自带头部（如 `## 部落信息`），原样发送；
//! - 提示/错误类：块引用，在群里视觉上与正文区分。
//!
//! 发送层若被平台拒绝 markdown（无权限等），自动降级为纯文本，见 `qq::Api::send_markdown`。

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    /// 操作成功：统一成功横幅
    Ok,
    /// 查询/列表：内容自带头部，原样发送
    Markdown,
    /// 提示/错误：块引用
    Plain,
}

#[derive(Debug, Clone)]
pub enum Reply {
    Text { kind: TextKind, content: String },
    /// 机器人本地生成的 PNG 字节，走 QQ 富媒体二进制直传
    Image(Vec<u8>),
}

impl Reply {
    /// 成功类回复：带「成功」标题与分割线
    pub fn ok(content: impl Into<String>) -> Self {
        Self::Text {
            kind: TextKind::Ok,
            content: content.into(),
        }
    }

    /// 查询/列表类回复：内容自带头部，原样 markdown 发送
    pub fn markdown(content: impl Into<String>) -> Self {
        Self::Text {
            kind: TextKind::Markdown,
            content: content.into(),
        }
    }

    /// 提示/错误类回复：渲染成块引用
    pub fn plain(content: impl Into<String>) -> Self {
        Self::Text {
            kind: TextKind::Plain,
            content: content.into(),
        }
    }

    /// 图片：本地生成的 PNG 字节
    pub fn image(bytes: Vec<u8>) -> Self {
        Self::Image(bytes)
    }

    /// 渲染成最终发送的 markdown 文本。群聊比单聊多一个前置换行，与旧实现一致。
    pub fn render(&self, is_group: bool) -> Option<String> {
        let body = match self {
            Reply::Text { kind, content } => match kind {
                TextKind::Ok => {
                    let detail = content.trim();
                    format!("## 成功\n***\n{detail}\n***\n橘子科技")
                }
                TextKind::Markdown => content.clone(),
                TextKind::Plain => content
                    .lines()
                    .map(|line| format!("> {line}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            },
            Reply::Image(_) => return None,
        };
        Some(if is_group { format!("\n{body}") } else { body })
    }

    /// 取出图片字节供发送出口使用（文本回复返回 None）
    pub fn image_bytes(&self) -> Option<Vec<u8>> {
        match self {
            Reply::Image(bytes) => Some(bytes.clone()),
            _ => None,
        }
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
        let rendered = Reply::ok("部落标签：#ABC\n").render(true).unwrap();
        assert_eq!(with_test_tag(rendered.clone(), None), rendered);
        assert_eq!(with_test_tag(rendered.clone(), Some("")), rendered);
    }

    #[test]
    fn tag_on_only_appends_one_line() {
        // 成功横幅 + 群聊前置换行的排版必须完整保留，只在末尾多一行
        let rendered = Reply::ok("部落标签：#ABC\n").render(true).unwrap();
        let tagged = with_test_tag(rendered.clone(), Some("【测试】"));
        assert!(tagged.starts_with(&rendered), "正文前缀被改动");
        assert_eq!(tagged, format!("{rendered}\n【测试】"));
        assert!(tagged.starts_with("\n## 成功\n***\n"));
        assert!(tagged.contains("***\n橘子科技\n【测试】"));
    }

    #[test]
    fn ok_reply_uses_banner_layout() {
        let rendered = Reply::ok("标签：#ABC\n名字：测试\n").render(false).unwrap();
        assert_eq!(rendered, "## 成功\n***\n标签：#ABC\n名字：测试\n***\n橘子科技");
    }

    #[test]
    fn plain_reply_becomes_block_quote() {
        let rendered = Reply::plain("系统繁忙，请稍后再试~").render(false).unwrap();
        assert_eq!(rendered, "> 系统繁忙，请稍后再试~");

        let multi = Reply::plain("用法：xxx\n说明：yyy").render(true).unwrap();
        assert_eq!(multi, "\n> 用法：xxx\n> 说明：yyy");
    }

    #[test]
    fn markdown_reply_passes_through() {
        let rendered = Reply::markdown("## 部落信息\n**标签**：#ABC").render(false).unwrap();
        assert_eq!(rendered, "## 部落信息\n**标签**：#ABC");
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
