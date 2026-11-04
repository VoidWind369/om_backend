//! 对战日记图片生成（版式移植自 `orange_om_server/src/om_api/record.rs`）。
//!
//! 数据由 om_backend 的 `/bot/record` 提供，机器人本地画图，不再调用外部图片服务、
//! 也不再自己直连数据库或签发 JWT。字体内嵌进二进制，运行时不读磁盘。

use anyhow::{anyhow, Result};
use image::{ColorType, DynamicImage, Rgba, RgbaImage};
use imageproc::definitions::HasWhite;
use serde::Deserialize;
use serde_json::Value;
use tiny_skia::{Color, Pixmap};

use crate::image::{
    draw_logo, font, png_bytes, rgba, Align, Coloring, Direction, Draw, ImagePicture, ImageText,
    RectRadius, RectRound,
};

/// 每页展示的场数，与生存环境图片服务的 `list=20` 一致
pub const DEFAULT_SIZE: usize = 20;

#[derive(Debug, Default, Deserialize)]
struct RecordData {
    #[serde(default)]
    result: String,
    #[serde(default)]
    method: String,
    state: Option<String>,
    opponent_clan: Option<RecordClan>,
    #[serde(default, rename = "scorechange")]
    score_change: Option<RecordScore>,
    tag: Option<String>,
    historical_score: Option<i64>,
    time: Option<i64>,
}

#[derive(Debug, Default, Clone, Deserialize)]
struct RecordClan {
    name: Option<String>,
    tag: Option<String>,
    union: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RecordScore {
    score: Option<i64>,
}

impl RectRound {
    /// 日记卡片背景色
    fn recode_bg(self) -> RectRound {
        self.set_fill(
            Coloring::new()
                .set_start_color(Color::from_rgba8(250, 230, 255, 255))
                .set_end_color(Color::from_rgba8(255, 230, 250, 255)),
        )
    }
}

/// 把后端的记录数组渲染成 PNG 字节
pub fn record_image(records: &[Value], size: usize) -> Result<Vec<u8>> {
    let data: Vec<RecordData> = records
        .iter()
        .take(size)
        .map(|item| {
            serde_json::from_value(item.clone())
                .map_err(|err| anyhow!("对战日记数据格式错误: {err}"))
        })
        .collect::<Result<_>>()?;

    let mut img_top = top()?;
    let mut img_bottom = bottom()?;
    let img_win = body_line().win()?;
    let img_lose = body_line().lose()?;
    let img_fail = body_line().fail()?;

    let width = img_win.width();
    let top_height = img_top.height();
    let list_height = img_win.height();
    let body_height = data.len() as u32 * list_height;
    let height = top_height + body_height + img_bottom.height();

    let mut base = DynamicImage::new(width, height, ColorType::Rgba8);

    let source_han_sans_cn = font(include_bytes!("assets/fonts/SourceHanSansCN-Bold.otf"))?;
    let fz_shh_jw = font(include_bytes!("assets/fonts/FZSHHJW.TTF"))?;
    let fzy3jw = font(include_bytes!("assets/fonts/FZY3JW.TTF"))?;

    // 标题
    ImageText::new("Orange", &fz_shh_jw, 88.0)
        .set_axis(241, 55)
        .set_color(Rgba([150, 30, 180, 255]))
        .draw_with(&mut img_top, 5);
    ImageText::new("对战日记", &fzy3jw, 72.0)
        .set_axis(556, 70)
        .set_color(Rgba([180, 30, 180, 255]))
        .draw_with(&mut img_top, 5);

    // 本方标签
    let data0tag = data
        .first()
        .and_then(|datum| datum.tag.clone())
        .filter(|tag| !tag.is_empty())
        .unwrap_or_else(|| "无数据".to_string());
    ImageText::new(&data0tag, &source_han_sans_cn, 45.0)
        .set_axis(380, 165)
        .set_color(Rgba::white())
        .set_aligns(vec![Align::Horizontally])
        .draw(&mut img_top);
    ImagePicture::new(img_top, 0).draw(&mut base);

    let font_size = 26.0;
    let body_down_y = 65;

    for (i, datum) in data.iter().enumerate() {
        let (mut img, text_color) = match datum.result.as_str() {
            "赢" => (img_win.clone(), Rgba([0, 61, 30, 255])),
            "输" => (img_lose.clone(), Rgba([122, 0, 9, 255])),
            _ => (img_fail.clone(), Rgba([30, 30, 30, 255])),
        };
        let opponent_clan = datum.opponent_clan.clone().unwrap_or_default();
        let y = top_height + list_height * i as u32;

        // 对方部落标签
        ImageText::new(
            &opponent_clan.tag.unwrap_or_default(),
            &source_han_sans_cn,
            font_size,
        )
        .set_axis(200, 30)
        .set_color(text_color)
        .set_aligns(vec![Align::Horizontally])
        .draw(&mut img);

        // 对方部落联盟
        ImageText::new(
            &opponent_clan.union.unwrap_or_default(),
            &source_han_sans_cn,
            font_size,
        )
        .set_axis(200, body_down_y)
        .set_color(Rgba([186, 60, 186, 200]))
        .set_aligns(vec![Align::Horizontally])
        .draw(&mut img);

        // 对方部落名字
        ImageText::new(
            &opponent_clan.name.unwrap_or_default(),
            &source_han_sans_cn,
            font_size,
        )
        .set_axis(320, 30)
        .set_color(Rgba([100, 70, 130, 255]))
        .draw(&mut img);

        // 匹配状态
        let state_time = format!(
            "{} | 轮次: {}",
            datum.state.as_deref().unwrap_or_default(),
            datum.time.unwrap_or_default()
        );
        ImageText::new(&state_time, &source_han_sans_cn, font_size)
            .set_axis(320, body_down_y)
            .set_color(Rgba([100, 70, 130, 255]))
            .draw(&mut img);

        // 上轮积分 / 当场积分
        let historical_score = datum.historical_score.unwrap_or_default().to_string();
        let score = datum
            .score_change
            .as_ref()
            .and_then(|change| change.score)
            .unwrap_or_default()
            .to_string();
        ImageText::new("积分              当场", &fzy3jw, font_size - 6.0)
            .set_axis(780, body_down_y + 7)
            .set_color(Rgba::white())
            .draw(&mut img);
        ImageText::new(&historical_score, &source_han_sans_cn, font_size)
            .set_axis(845, body_down_y + 2)
            .set_color(Rgba::white())
            .set_aligns(vec![Align::Horizontally])
            .draw(&mut img);
        ImageText::new(&score, &source_han_sans_cn, font_size)
            .set_axis(950, body_down_y + 2)
            .set_color(Rgba::white())
            .set_aligns(vec![Align::Horizontally])
            .draw(&mut img);

        // 输赢
        ImageText::new(&datum.method, &source_han_sans_cn, font_size + 2.0)
            .set_axis(1040, 55)
            .set_color(Rgba::white())
            .set_aligns(vec![Align::Horizontally, Align::Vertically])
            .draw(&mut img);

        // 序号
        ImageText::new(&(i + 1).to_string(), &fz_shh_jw, 52.0)
            .set_axis(52, 48)
            .set_color(Rgba([180, 30, 180, 200]))
            .set_aligns(vec![Align::Horizontally, Align::Vertically])
            .draw(&mut img);

        ImagePicture::new(img, 0)
            .set_axis(0, y as i32)
            .draw(&mut base);
    }

    ImageText::new("橘子科技提供技术支持", &fz_shh_jw, 30.0)
        .set_axis(540, 37)
        .set_color(Rgba([180, 30, 180, 255]))
        .set_aligns(vec![Align::Horizontally, Align::Vertically])
        .draw_with(&mut img_bottom, 16);

    ImagePicture::new(img_bottom, 0)
        .set_axis(0, (top_height + body_height) as i32)
        .draw(&mut base);

    png_bytes(base)
}

/// # body 线框样式
fn body_line() -> RectRound {
    RectRound::new(1060, 100)
        .set_radius(RectRadius::new(20.0))
        .set_stroke(
            Coloring::new_stroke(2.0)
                .set_start_color(Color::from_rgba8(255, 135, 240, 255))
                .set_end_color(Color::from_rgba8(200, 135, 255, 255)),
        )
        .set_fill_none()
        .set_padding(2.0)
}

fn label() -> RectRound {
    RectRound::new(200, 35)
}

fn right_bg() -> RectRound {
    RectRound::new(70, 70)
        .set_radius(RectRadius::new_left(30.0))
        .set_fill(Coloring::new().set_color(Color::from_rgba8(255, 230, 250, 255)))
}

fn body_background() -> RectRound {
    RectRound::new(1080, 110).recode_bg()
}

fn left_bottom_label() -> RectRound {
    label()
        .set_radius(RectRadius::new_bottom(15.0))
        .set_fill(Coloring::new().set_color(Color::from_rgba8(245, 200, 240, 240)))
}

fn left_win_label() -> RectRound {
    label()
        .set_radius(RectRadius::new_top(15.0))
        .set_fill(
            Coloring::new()
                .set_color(Color::from_rgba8(0, 104, 55, 60))
                .set_direction(Direction::Vertically),
        )
}

fn left_lose_label() -> RectRound {
    label()
        .set_radius(RectRadius::new_top(15.0))
        .set_fill(
            Coloring::new()
                .set_color(Color::from_rgba8(158, 0, 93, 60))
                .set_direction(Direction::Vertically),
        )
}

fn left_fail_label() -> RectRound {
    label()
        .set_radius(RectRadius::new_top(15.0))
        .set_fill(Coloring::new().set_color(Color::from_rgba8(51, 51, 51, 60)))
}

fn right_bottom_label() -> RectRound {
    RectRound::new(215, 28)
        .set_fill(
            Coloring::new()
                .set_start_color(Color::from_rgba8(255, 135, 240, 255))
                .set_end_color(Color::from_rgba8(200, 135, 255, 255)),
        )
        .set_radius(RectRadius::new(10.0))
}

impl RectRound {
    fn win(self) -> Result<RgbaImage> {
        let main_color = Color::from_rgba8(0, 104, 55, 180);
        rgba(self.draw_ele(main_color, left_win_label()))
    }

    fn lose(self) -> Result<RgbaImage> {
        let main_color = Color::from_rgba8(158, 0, 93, 180);
        rgba(self.draw_ele(main_color, left_lose_label()))
    }

    fn fail(self) -> Result<RgbaImage> {
        let main_color = Color::from_rgba8(51, 51, 51, 180);
        rgba(self.draw_ele(main_color, left_fail_label()))
    }

    fn draw_ele(self, right_color: Color, left_label: RectRound) -> Pixmap {
        let mut bg = body_background().create_pixmap();

        let right = Self::new(60, 50)
            .set_radius(RectRadius::new(20.0))
            .set_fill(Coloring::new().set_color(right_color));

        let padding = 10;
        self.draw(&mut bg, padding, padding);
        left_label.draw(&mut bg, padding + 90, padding + 15);
        left_bottom_label().draw(&mut bg, padding + 90, padding + 50);
        right_bottom_label().draw(&mut bg, padding + 757, padding + 57);
        right_bg().draw(&mut bg, padding + 990, padding + 15);
        right.draw(&mut bg, padding + 1000, padding + 25);
        bg
    }
}

fn top() -> Result<RgbaImage> {
    let mut bg = RectRound::new(1080, 240).recode_bg().create_pixmap();
    draw_logo(&mut bg, 54, 50, "pink");
    RectRound::new(285, 60)
        .set_radius(RectRadius::new(30.0))
        .set_fill(
            Coloring::new()
                .set_start_color(Color::from_rgba8(130, 30, 180, 255))
                .set_end_color(Color::from_rgba8(200, 30, 180, 255)),
        )
        .draw(&mut bg, 240, 160);
    rgba(bg)
}

fn bottom() -> Result<RgbaImage> {
    let mut bg = RectRound::new(1080, 70).recode_bg().create_pixmap();
    RectRound::new(1080, 60)
        .set_fill(
            Coloring::new()
                .set_start_color(Color::from_rgba8(46, 49, 146, 10))
                .set_end_color(Color::from_rgba8(102, 45, 145, 10)),
        )
        .set_radius(RectRadius::new_top(30.0))
        .draw(&mut bg, 0, 10);
    rgba(bg)
}
