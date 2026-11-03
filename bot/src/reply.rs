//! 回复内容与排版。
//!
//! 旧实现把成功横幅、群聊前置换行散落在各处，这里收敛成一处，
//! 行为与老机器人保持一致（成功提示带横幅，错误提示原样发出）。

use serde_json::Value;

use crate::qq::ImageSource;

const SUCCESS_PREFIX: &str = "**********成功**********\n";
const SUCCESS_SUFFIX: &str = "********橘子科技********";

#[derive(Debug, Clone)]
pub enum Reply {
    Text { content: String, decorate: bool },
    Image(String),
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

    /// 图片：URL 或本地路径
    pub fn image(source: impl Into<String>) -> Self {
        Self::Image(source.into())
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

    pub fn image_source(&self) -> Option<ImageSource> {
        match self {
            Reply::Image(spec) => Some(ImageSource::parse(spec)),
            _ => None,
        }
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
