use crate::image::Draw;
use image::RgbaImage;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, Point, SpreadMode, Stroke, Transform,
};

/// # 圆角矩形
#[derive(Clone)]
pub struct RectRound {
    /// # 宽
    width: u32,
    /// # 高
    height: u32,
    /// # 圆角
    radius: RectRadius,
    /// # 描边
    stroke: Option<Coloring>,
    /// # 填充
    fill: Option<Coloring>,
    /// # 内偏移
    padding: f32,
}

/// # 圆角参数
#[derive(Clone)]
pub struct RectRadius {
    /// # 左上
    left_top: f32,
    /// # 右上
    right_top: f32,
    /// # 右下
    right_bottom: f32,
    /// # 右下
    left_bottom: f32,
}

/// # 上色参数
#[derive(Clone)]
pub struct Coloring {
    /// # 描边大小
    weight: f32,
    /// # 渐变起始色
    start_color: Color,
    /// # 渐变结束色
    end_color: Color,
    /// # 渐变方向
    direction: Direction,
}

/// # 渐变方向
#[derive(Clone)]
pub enum Direction {
    /// # 横向
    Horizontally,
    /// # 纵向
    Vertically,
}

impl RectRound {
    /// # 创建圆角矩形
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            radius: RectRadius::new(0.0),
            stroke: None,
            fill: Some(Coloring::new()),
            padding: 0.0,
        }
    }

    /// # 设置圆角
    pub fn set_radius(mut self, radius: RectRadius) -> Self {
        self.radius = radius;
        self
    }

    pub fn set_stroke(mut self, coloring: Coloring) -> Self {
        self.stroke = Some(coloring);
        self
    }

    pub fn set_fill(mut self, coloring: Coloring) -> Self {
        self.fill = Some(coloring);
        self
    }

    pub fn set_stroke_none(mut self) -> Self {
        self.stroke = None;
        self
    }

    pub fn set_fill_none(mut self) -> Self {
        self.fill = None;
        self
    }

    /// # 设置内偏移
    pub fn set_padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    /// # 转化成RgbaImage
    pub fn rgba_image(self) -> Option<RgbaImage> {
        RgbaImage::from_raw(
            self.width,
            self.height,
            self.create_pixmap().encode_png().unwrap(),
        )
    }
}

impl Coloring {
    /// # 创建颜色
    pub fn new() -> Self {
        Self {
            weight: 0.0,
            start_color: Color::WHITE,
            end_color: Color::WHITE,
            direction: Direction::Horizontally,
        }
    }

    pub fn new_stroke(weight: f32) -> Self {
        Self {
            weight,
            start_color: Color::WHITE,
            end_color: Color::WHITE,
            direction: Direction::Horizontally,
        }
    }

    /// # 设置颜色
    pub fn set_color(mut self, color: Color) -> Self {
        self.start_color = color;
        self.end_color = color;
        self
    }

    /// # 设置渐变起始色
    pub fn set_start_color(mut self, start_color: Color) -> Self {
        self.start_color = start_color;
        self
    }

    /// # 设置渐变结束色
    pub fn set_end_color(mut self, end_color: Color) -> Self {
        self.end_color = end_color;
        self
    }

    /// # 设置渐变方向
    pub fn set_direction(mut self, direction: Direction) -> Self {
        self.direction = direction;
        self
    }

    ///
    ///
    /// # 创建颜色
    ///
    /// * `rect`: self所属的RectRound圆角矩形
    ///
    /// returns: Paint
    ///
    /// # Examples
    ///
    /// ```
    /// if let Some(coloring) = &self.fill {
    ///     // 绘制填充到 Pixmap 上
    ///     pixmap.fill_path(
    ///         path,
    ///         &coloring.new_paint(&self),
    ///         FillRule::default(),
    ///         Transform::identity(),
    ///         None,
    ///     );
    /// }
    /// ```
    pub fn new_paint(&self, rect: &RectRound) -> Paint<'_> {
        let mut paint = Paint::default();
        paint.anti_alias = true;

        if self.start_color == self.end_color {
            paint.set_color(self.start_color);
        } else {
            let (start_point, end_point) = match self.direction {
                Direction::Horizontally => (
                    Point::from_xy(0.0, rect.height as f32 / 2.0),
                    Point::from_xy(rect.width as f32, rect.height as f32 / 2.0),
                ),
                Direction::Vertically => (
                    Point::from_xy(rect.width as f32 / 2.0, 0.0),
                    Point::from_xy(rect.width as f32 / 2.0, rect.height as f32),
                ),
            };
            paint.shader = LinearGradient::new(
                start_point,
                end_point,
                vec![
                    GradientStop::new(0.0, self.start_color),
                    GradientStop::new(1.0, self.end_color),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap();
        }
        paint
    }
}

impl Draw for RectRound {
    /// # 图形元素
    fn create_pixmap(self) -> Pixmap {
        // 创建一个 Pixmap 用来渲染
        let mut pixmap = Pixmap::new(self.width, self.height).unwrap();

        // 创建路径
        let path = &self
            .radius
            .builder(
                self.padding,
                self.padding,
                self.width as f32 - self.padding,
                self.height as f32 - self.padding,
            )
            .unwrap();

        if let Some(coloring) = &self.fill {
            // 绘制填充到 Pixmap 上
            pixmap.fill_path(
                path,
                &coloring.new_paint(&self),
                FillRule::default(),
                Transform::identity(),
                None,
            );
        }

        if let Some(coloring) = &self.stroke {
            let p = self.padding + coloring.weight / 2.0;
            let path_r = &self
                .radius
                .builder(
                    self.padding,
                    self.padding,
                    self.width as f32 - p,
                    self.height as f32 - p,
                )
                .unwrap();

            // 描边
            let mut stroke = Stroke::default();
            stroke.width = coloring.weight;
            stroke.line_cap = LineCap::Round;
            stroke.line_join = LineJoin::Round;

            // 绘制描边到 Pixmap 上
            pixmap.stroke_path(
                path_r,
                &&coloring.new_paint(&self),
                &stroke,
                Transform::identity(),
                None,
            );
        }

        pixmap
    }
}

impl RectRadius {
    /// # 设置圆角
    /// * 所有角弧度相同
    pub fn new(round: f32) -> Self {
        Self {
            left_top: round,
            right_top: round,
            right_bottom: round,
            left_bottom: round,
        }
    }

    /// # 设置圆角
    /// * 仅顶部圆角
    pub fn new_top(round: f32) -> Self {
        Self {
            left_top: round,
            right_top: round,
            right_bottom: 0.0,
            left_bottom: 0.0,
        }
    }

    /// # 设置圆角
    /// * 仅底部圆角
    pub fn new_bottom(round: f32) -> Self {
        Self {
            left_top: 0.0,
            right_top: 0.0,
            right_bottom: round,
            left_bottom: round,
        }
    }

    /// # 设置圆角
    /// * 仅左侧圆角
    pub fn new_left(round: f32) -> Self {
        Self {
            left_top: round,
            right_top: 0.0,
            right_bottom: 0.0,
            left_bottom: round,
        }
    }

    fn builder(&self, x: f32, y: f32, width: f32, height: f32) -> Option<Path> {
        let mut builder = PathBuilder::new();
        builder.move_to(x + self.left_top, y);
        builder.line_to(x + width - self.right_top, y);
        builder.quad_to(x + width, y, x + width, y + self.right_top);
        builder.line_to(x + width, y + height - self.right_bottom);
        builder.quad_to(
            x + width,
            y + height,
            x + width - self.right_bottom,
            y + height,
        );
        builder.line_to(x + self.left_bottom, y + height);
        builder.quad_to(x, y + height, x, y + height - self.left_bottom);
        builder.line_to(x, y + self.left_top);
        builder.quad_to(x, y, x + self.left_top, y);
        builder.close();
        builder.finish()
    }
}
