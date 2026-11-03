//! 标签与输赢判定。此模块为纯函数，便于单测覆盖最核心的匹配规则。

use crate::error::{AppError, AppResult};

/// 旧 `common.FormatTag`：统一大小写、去空格、把易混字符归一
pub fn format_tag(raw: &str) -> String {
    raw.trim()
        .to_uppercase()
        .replace(' ', "")
        .replace('O', "0")
        .replace('井', "#")
        .replace('＃', "#")
}

/// 旧 `common.judge_tag_all_state` 里的标签归一（去掉 # 与井号）
pub fn normalize_for_lookup(raw: &str) -> String {
    raw.trim()
        .to_uppercase()
        .replace(' ', "")
        .replace('O', "0")
        .replace('井', "")
        .replace('＃', "")
        .replace('#', "")
}

/// 旧正则是 `^#[A-Za-z0-9]{3,15}$`
pub fn tag_is_valid(tag: &str) -> bool {
    let bytes = tag.as_bytes();
    if bytes.len() < 4 || bytes.len() > 16 || bytes[0] != b'#' {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric())
}

/// 旧 `RecoreSerializer.tag_result`。
///
/// 与旧实现的唯一差异：旧代码把 `0` 替换成 `O` 后**回写**到了 validated_data，
/// 导致入库的标签被改写成含 `O` 的错误值。这里只在比较副本上做替换。
pub fn decide_by_tag(
    mine: &str,
    theirs: &str,
    partner: bool,
    judge_high_wins: bool,
    my_alliance: i16,
) -> AppResult<i16> {
    let judge = if partner {
        let mine_char = mine.as_bytes().get(3).copied().unwrap_or(0);
        let theirs_char = theirs.as_bytes().get(3).copied().unwrap_or(0);
        ((mine_char as u32) + (theirs_char as u32)) % 2 == 0
    } else {
        let mut value = judge_high_wins;
        if my_alliance == 7 {
            value = !value;
        }
        value
    };

    let mine_norm: Vec<char> = if partner {
        mine.chars().collect()
    } else {
        mine.replace('0', "O").chars().collect()
    };
    let theirs_norm: Vec<char> = if partner {
        theirs.chars().collect()
    } else {
        theirs.replace('0', "O").chars().collect()
    };

    let max_len = mine_norm.len().max(theirs_norm.len());
    let mut my_win = 0i32;
    let mut opponent_win = 0i32;

    for index in 1..max_len {
        let a = mine_norm.get(index).copied().unwrap_or('0');
        let b = theirs_norm.get(index).copied().unwrap_or('0');
        if a == b {
            continue;
        }
        if index > 3 && my_win != opponent_win {
            break;
        }
        if a > b {
            my_win += 1;
        } else {
            opponent_win += 1;
        }
    }

    if my_win == opponent_win {
        return Err(AppError::biz("系统无法判定输赢"));
    }

    let win = (judge && my_win > opponent_win) || (!judge && my_win < opponent_win);
    Ok(if win { 1 } else { -1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_tag_like_legacy() {
        assert_eq!(format_tag(" #2y0luyq8 "), "#2Y0LUYQ8");
        assert_eq!(format_tag("井2Y0LUYQ8"), "#2Y0LUYQ8");
        assert_eq!(format_tag("＃2y0luyq8"), "#2Y0LUYQ8");
        // 用户输入大写 O 视作数字 0
        assert_eq!(format_tag("#2YO"), "#2Y0");
    }

    #[test]
    fn validates_tag_shape() {
        assert!(tag_is_valid("#2Y0LUYQ8"));
        assert!(!tag_is_valid("2Y0LUYQ8"));
        assert!(!tag_is_valid("#2Y"));
        assert!(!tag_is_valid("#2Y0LUYQ8-"));
    }

    #[test]
    fn higher_tag_wins_when_judge_true() {
        // 第 1 位 'Z' > 'A'，直接判赢
        let result = decide_by_tag("#ZABC", "#AABC", false, true, 0).unwrap();
        assert_eq!(result, 1);
        let result = decide_by_tag("#ZABC", "#AABC", false, false, 0).unwrap();
        assert_eq!(result, -1);
    }

    #[test]
    fn union_seven_inverts_judge() {
        let normal = decide_by_tag("#ZABC", "#AABC", false, true, 0).unwrap();
        let inverted = decide_by_tag("#ZABC", "#AABC", false, true, 7).unwrap();
        assert_eq!(normal, -inverted);
    }

    #[test]
    fn equal_tags_cannot_be_decided() {
        let err = decide_by_tag("#ABC1", "#ABC1", false, true, 0).unwrap_err();
        assert!(err.to_string().contains("无法判定"));
    }

    #[test]
    fn partner_mode_uses_fourth_char_parity() {
        // '#'+'A'... 第 4 个字符（索引 3）决定判定方向；这里只验证能出结果不报错
        let result = decide_by_tag("#ABCD", "#ABCE", true, true, 0).unwrap();
        assert!(result == 1 || result == -1);
    }
}
