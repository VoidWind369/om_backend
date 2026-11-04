//! 回复内容与排版。
//!
//! 旧实现把成功横幅、群聊前置换行散落在各处，这里收敛成一处，
//! 行为与老机器人保持一致（成功提示带横幅，错误提示原样发出）。

use serde_json::Value;

const SUCCESS_PREFIX: &str = "**********成功**********\n";
const SUCCESS_SUFFIX: &str = "********橘子科技********";

#[derive(Debug, Clone)]
pub enum Reply {
    Text { content: String, decorate: bool },
    /// 机器人本地生成的 PNG 字节，走 QQ 富媒体二进制直传
    Image(Vec<u8>),
}

impl Reply {
    /// 成功类回复：带「成功」横幅
    pub fn ok(content: impl Into<String>) -> Self {
        Self::Text {
            content: content.into(),
            decorate: true,
        }
    }

    /// 普通回复：原样发出（错误提示、提示语）
    pub fn plain(content: impl Into<String>) -> Self {
        Self::Text {
            content: content.into(),
            decorate: false,
        }
    }

    /// 图片：本地生成的 PNG 字节
    pub fn image(bytes: Vec<u8>) -> Self {
        Self::Image(bytes)
    }

    /// 渲染成最终发送的文本。群聊比单聊多一个前置换行，与旧实现一致。
    pub fn render(&self, is_group: bool) -> Option<String> {
        match self {
            Reply::Text { content, decorate } => {
                let body = if *decorate {
                    format!("{SUCCESS_PREFIX}{content}{SUCCESS_SUFFIX}")
                } else {
                    content.clone()
                };
                Some(if is_group { format!("\n{body}") } else { body })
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
}

/// 在渲染完成的文本末尾追加测试标识（独立一行）。
/// 正文排版一个字符都不动；`tag` 为 None 时原样返回，
/// 保证关闭开关后输出与生存环境逐字一致。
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
        let rendered = Reply::ok("部落标签：#ABC\n名字：测试\n").render(true).unwrap();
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
        assert!(tagged.starts_with("\n**********成功**********\n"));
        assert!(tagged.contains("********橘子科技********\n【测试】"));
    }

    #[test]
    fn plain_reply_keeps_its_layout() {
        let rendered = Reply::plain("系统繁忙，请稍后再试~").render(false).unwrap();
        let tagged = with_test_tag(rendered.clone(), Some("【测试】"));
        assert_eq!(tagged, "系统繁忙，请稍后再试~\n【测试】");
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
