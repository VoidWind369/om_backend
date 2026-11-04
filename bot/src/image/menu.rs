//! 指令图片生成（版式移植自 `orange_om_server/src/om_api/menu.rs`）。
//!
//! 菜单内容通过参数传入：机器人正式入口传 `command::HELP`，保证菜单图与
//! 实际可执行的指令永远是同一份数据。字体与背景内嵌进二进制，运行时不读
//! 磁盘、不依赖外部图片服务。

use anyhow::{anyhow, Result};
use image::{load_from_memory, ColorType, DynamicImage, Rgba, RgbaImage};
use imageproc::definitions::{HasBlack, HasWhite};
use tiny_skia::{Color, Pixmap};

use crate::image::{
    font, png_bytes, rgba, Align, Coloring, Direction, Draw, ImagePicture, ImageText, RectRadius,
    RectRound,
};

const TITLE: &str = "橘子果果酱";

/// 生成指令菜单图的 PNG 字节。`items` 为 (指令, 说明) 列表，
/// 机器人正式入口传 `command::HELP`，保证图上内容与可执行指令一致。
pub fn menu_image(items: &[(&str, &str)]) -> Result<Vec<u8>> {
    let mut img_top = top()?;
    let img_body = body_data()?;
    let mut img_bottom = bottom()?;

    let top_height = img_top.height();
    let body_height = if items.len() % 2 == 0 {
        items.len() as u32 * 160 / 2
    } else {
        (items.len() + 1) as u32 * 160 / 2
    } + 20;
    let bottom_height = img_bottom.height();

    let mut base = DynamicImage::new(
        1080,
        top_height + body_height + bottom_height,
        ColorType::Rgba8,
    );
    let menu_bg = load_from_memory(include_bytes!("assets/menu_bg.png"))?.to_rgba8();
    ImagePicture::new(menu_bg, top_height + body_height + bottom_height)
        .set_aligns(vec![Align::Horizontally])
        .draw(&mut base);

    let source_han_sans_cn = font(include_bytes!("assets/fonts/SourceHanSansCN-Bold.otf"))?;
    let fz_shh_jw = font(include_bytes!("assets/fonts/FZSHHJW.TTF"))?;
    let fz_zq_jw = font(include_bytes!("assets/fonts/FZZQJW.TTF"))?;

    // 标题
    ImageText::new(TITLE, &fz_shh_jw, 88.0)
        .set_axis(540, 55)
        .set_color(Rgba::white())
        .set_aligns(vec![Align::Horizontally])
        .draw_with(&mut img_top, 15);

    // 顶部写入 base
    ImagePicture::new(img_top, 0).draw(&mut base);

    let (mut x, mut y) = (0, 0);
    for (i, (name, remark)) in items.iter().enumerate() {
        let mut img = img_body.clone();

        ImageText::new(name, &source_han_sans_cn, 30.0)
            .set_axis(40, 10)
            .set_color(Rgba([255, 250, 180, 255]))
            .draw(&mut img);

        ImageText::new(remark, &fz_zq_jw, 20.0)
            .set_color(Rgba::black())
            .set_axis(40, 55)
            .draw(&mut img);

        // 底部写入 base
        ImagePicture::new(img, 0)
            .set_axis(39 + x, 230 + y)
            .draw(&mut base);

        if i % 2 == 0 {
            x = 522;
        } else {
            x = 0;
            y += 160;
        }
    }

    ImageText::new("橘子科技提供技术支持", &fz_shh_jw, 30.0)
        .set_axis(540, 37)
        .set_aligns(vec![Align::Horizontally, Align::Vertically])
        .draw_with(&mut img_bottom, 12);

    // 底部写入 base
    ImagePicture::new(img_bottom, 0)
        .set_axis(0, (top_height + body_height) as i32)
        .draw(&mut base);

    png_bytes(base)
}

/// 顶部
fn top() -> Result<RgbaImage> {
    let mut bg = RectRound::new(1080, 200)
        .set_fill(Coloring::new().set_color(Color::from_rgba8(228, 215, 255, 0)))
        .create_pixmap();

    RectRound::new(1080, 200)
        .set_radius(RectRadius::new_bottom(30.0))
        .set_fill(
            Coloring::new()
                .set_start_color(Color::from_rgba8(195, 13, 35, 255 / 10 * 7))
                .set_end_color(Color::from_rgba8(234, 85, 20, 255 / 10 * 7)),
        )
        .draw(&mut bg, 0, 0);

    rgba(bg)
}

/// 卡片底图
fn body_data() -> Result<RgbaImage> {
    let mut body = Pixmap::new(480, 130).ok_or_else(|| anyhow!("创建卡片画布失败"))?;

    RectRound::new(480, 50)
        .set_radius(RectRadius::new_top(42.0))
        .set_fill(
            Coloring::new()
                .set_start_color(Color::from_rgba8(195, 13, 35, 255 / 10 * 9))
                .set_end_color(Color::from_rgba8(234, 85, 20, 255 / 10 * 9))
                .set_direction(Direction::Vertically),
        )
        .draw(&mut body, 0, 0);

    RectRound::new(480, 80)
        .set_radius(RectRadius::new_bottom(42.0))
        .draw(&mut body, 0, 50);

    rgba(body)
}

/// 底部
fn bottom() -> Result<RgbaImage> {
    let mut bg = RectRound::new(1080, 70)
        .set_fill(Coloring::new().set_color(Color::from_rgba8(150, 215, 255, 0)))
        .create_pixmap();
    RectRound::new(1080, 60)
        .set_fill(
            Coloring::new()
                .set_start_color(Color::from_rgba8(195, 13, 35, 255 / 10 * 9))
                .set_end_color(Color::from_rgba8(234, 85, 20, 255 / 10 * 9)),
        )
        .draw(&mut bg, 0, 10);
    rgba(bg)
}
