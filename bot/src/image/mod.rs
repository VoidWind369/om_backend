//! 图片生成：移植自补充项目 `orange_om_server` 的绘图工具 + 菜单/日记两个生成模块。
//!
//! 机器人本地直接产出 PNG 字节，经 QQ 富媒体的 `file_data`（二进制直传）发送，
//! 不再依赖外部图片服务，也不再需要公网图床或 URL 转存。
//!
//! 绘图工具（circle/flower/image_draw/rect_round）是原样移植的工具箱，
//! 部分方法暂未被菜单/日记生成器用到，保留以维持与源项目一致。

#![allow(dead_code)]

mod circle;
mod flower_draw;
mod image_draw;
mod rect_round;

pub use circle::*;
pub use flower_draw::*;
pub use image_draw::*;
pub use rect_round::*;

pub mod menu;
pub mod record;

use std::io::Cursor;

use ab_glyph::FontArc;
use anyhow::{anyhow, Result};
use image::{DynamicImage, ImageFormat, RgbaImage};
use tiny_skia::{Pixmap, PixmapPaint, Transform};

/// # 创建图形元素
pub trait Draw {
    fn create_pixmap(self) -> Pixmap;

    fn draw(self, base_pixmap: &mut Pixmap, x: i32, y: i32)
    where
        Self: Sized,
    {
        base_pixmap.draw_pixmap(
            x,
            y,
            self.create_pixmap().as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
}

/// DynamicImage → PNG 字节。图片不落盘，直接交给 QQ 富媒体二进制上传。
pub fn png_bytes(image: DynamicImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    image.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?;
    Ok(bytes)
}

/// 内嵌字体 → ab_glyph 字体（`FontArc::try_from_slice` 要求 `'static` 数据，
/// 与 `include_bytes!` 内嵌资源的形态正好匹配）
pub(crate) fn font(bytes: &'static [u8]) -> Result<FontArc> {
    FontArc::try_from_slice(bytes).map_err(|err| anyhow!("内嵌字体加载失败: {err:?}"))
}

/// tiny-skia 画布 → image 位图
pub(crate) fn rgba(pixmap: Pixmap) -> Result<RgbaImage> {
    RgbaImage::from_raw(pixmap.width(), pixmap.height(), pixmap.take())
        .ok_or_else(|| anyhow!("pixmap 转 RgbaImage 失败"))
}
