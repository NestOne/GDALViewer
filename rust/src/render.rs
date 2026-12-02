use anyhow::{Context, Result, ensure};

use crate::raster::{BandInfo, BandRole, RasterInfo, RasterPixels, RasterWindow, ReadRequest};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayMode {
    Original,
    Composite {
        red: usize,
        green: usize,
        blue: usize,
    },
    Single(usize),
}

pub struct ColorMapping {
    bands: Vec<usize>,
    layout: ColorLayout,
    stretch: Vec<BandStretch>,
    alpha: Option<Alpha>,
}

enum ColorLayout {
    Empty,
    Gray,
    Rgb([usize; 3]),
    Indexed(Vec<[u8; 4]>),
}

#[derive(Clone, Copy)]
struct Alpha {
    slot: usize,
    max: f64,
}

enum BandStretch {
    Byte,
    Auto(Option<Stretch>),
}

#[derive(Clone, Copy)]
enum Stretch {
    Byte,
    Range { low: f64, high: f64 },
}

impl ColorMapping {
    pub fn for_mode(info: &RasterInfo, mode: DisplayMode) -> Self {
        Self::for_bands(&info.bands, mode)
    }

    fn for_bands(info: &[BandInfo], mode: DisplayMode) -> Self {
        let mut bands = Vec::with_capacity(4);
        let layout = match mode {
            DisplayMode::Composite { red, green, blue }
                if [red, green, blue].iter().all(|&index| index < info.len()) =>
            {
                rgb_layout(&mut bands, [red, green, blue])
            }
            DisplayMode::Single(index) if index < info.len() => {
                bands.push(index);
                ColorLayout::Gray
            }
            _ => original_layout(info, &mut bands),
        };
        let stretch = if matches!(layout, ColorLayout::Indexed(_)) {
            Vec::new()
        } else {
            bands
                .iter()
                .map(|&index| {
                    if info[index].is_byte {
                        BandStretch::Byte
                    } else {
                        BandStretch::Auto(None)
                    }
                })
                .collect()
        };

        // A selected alpha band is shown as image data. A separate alpha band supplies opacity.
        let alpha = info
            .iter()
            .position(|band| band.role == BandRole::Alpha)
            .filter(|index| !bands.contains(index))
            .map(|index| {
                let slot = bands.len();
                bands.push(index);
                Alpha {
                    slot,
                    max: alpha_max(&info[index]),
                }
            });
        Self {
            bands,
            layout,
            stretch,
            alpha,
        }
    }

    /// Source bands in the order expected in every read, with duplicate selections removed.
    pub fn bands(&self) -> &[usize] {
        &self.bands
    }

    /// Whether numeric channels can benefit from fitting a display stretch.
    pub fn uses_stretch(&self) -> bool {
        self.stretch
            .iter()
            .any(|scale| matches!(scale, BandStretch::Auto(_)))
    }

    /// Estimate display ranges from a fit preview to keep colors stable while zooming.
    pub fn prepare(&mut self, pixels: &RasterPixels) -> Result<()> {
        self.validate_pixels(pixels)?;
        for (stretch, band) in self.stretch.iter_mut().zip(&pixels.bands) {
            if let BandStretch::Auto(range) = stretch {
                *range = Stretch::estimate(band);
            }
        }
        Ok(())
    }

    /// Convert a window to unpremultiplied, row-major RGBA.
    pub fn render(&self, pixels: &RasterPixels) -> Result<Vec<u8>> {
        let count = self.validate_pixels(pixels)?;
        let byte_count = count.checked_mul(4).context("RGBA 图像尺寸过大")?;
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(byte_count)
            .context("无法分配 RGBA 图像内存")?;

        let mut stretches = [Stretch::Byte; 3];
        for ((resolved, stretch), band) in
            stretches.iter_mut().zip(&self.stretch).zip(&pixels.bands)
        {
            if let BandStretch::Auto(prepared) = stretch {
                *resolved = prepared
                    .or_else(|| Stretch::estimate(band))
                    .unwrap_or(Stretch::Byte);
            }
        }
        for index in 0..count {
            rgba.extend_from_slice(&self.pixel(pixels, &stretches, index).unwrap_or([0; 4]));
        }
        Ok(rgba)
    }

    fn validate_pixels(&self, pixels: &RasterPixels) -> Result<usize> {
        let count = (pixels.width as usize)
            .checked_mul(pixels.height as usize)
            .context("栅格窗口尺寸过大")?;
        ensure!(
            pixels.bands.len() == self.bands.len(),
            "读取的波段数量与显示配置不一致"
        );
        ensure!(
            pixels.bands.iter().all(|band| band.len() == count),
            "波段长度与栅格窗口尺寸不一致"
        );
        Ok(count)
    }

    fn pixel(
        &self,
        pixels: &RasterPixels,
        stretches: &[Stretch; 3],
        index: usize,
    ) -> Option<[u8; 4]> {
        let read_color = |slot: usize| {
            let value = pixels.bands[slot][index];
            value.is_finite().then(|| stretches[slot].byte(value))
        };

        let mut color = match &self.layout {
            ColorLayout::Empty => return None,
            ColorLayout::Gray => {
                let gray = read_color(0)?;
                [gray, gray, gray, 255]
            }
            ColorLayout::Rgb([red, green, blue]) => [
                read_color(*red)?,
                read_color(*green)?,
                read_color(*blue)?,
                255,
            ],
            ColorLayout::Indexed(palette) => {
                let entry = pixels.bands[0][index];
                if entry >= 0.0 && entry < palette.len() as f64 && entry.fract() == 0.0 {
                    palette[entry as usize]
                } else {
                    return None;
                }
            }
        };
        if let Some(alpha) = self.alpha {
            let value = pixels.bands[alpha.slot][index];
            if !value.is_finite() {
                return None;
            }
            let opacity = (value / alpha.max).clamp(0.0, 1.0);
            color[3] = (f64::from(color[3]) * opacity).round() as u8;
        }
        Some(color)
    }
}

fn rgb_layout(bands: &mut Vec<usize>, colors: [usize; 3]) -> ColorLayout {
    let slots = colors.map(|index| {
        if let Some(slot) = bands.iter().position(|&band| band == index) {
            return slot;
        }
        let slot = bands.len();
        bands.push(index);
        slot
    });
    ColorLayout::Rgb(slots)
}

fn original_layout(info: &[BandInfo], bands: &mut Vec<usize>) -> ColorLayout {
    let role_index = |role| info.iter().position(|band| band.role == role);
    if let [Some(red), Some(green), Some(blue)] =
        [BandRole::Red, BandRole::Green, BandRole::Blue].map(role_index)
    {
        return rgb_layout(bands, [red, green, blue]);
    }
    if let Some((index, palette)) = info.iter().enumerate().find_map(|(index, band)| {
        let palette = band.palette.as_ref()?;
        (!palette.is_empty()).then_some((index, palette))
    }) {
        bands.push(index);
        return ColorLayout::Indexed(palette.clone());
    }
    if let Some(gray) = role_index(BandRole::Gray) {
        bands.push(gray);
        return ColorLayout::Gray;
    }

    let mut ordinary = (0..info.len()).filter(|&index| info[index].role != BandRole::Alpha);
    match [ordinary.next(), ordinary.next(), ordinary.next()] {
        [Some(red), Some(green), Some(blue)] => rgb_layout(bands, [red, green, blue]),
        [Some(gray), _, _] => {
            bands.push(gray);
            ColorLayout::Gray
        }
        [None, _, _] if !info.is_empty() => {
            bands.push(0);
            ColorLayout::Gray
        }
        _ => ColorLayout::Empty,
    }
}

fn alpha_max(band: &BandInfo) -> f64 {
    match band.data_type.as_str() {
        "Int8" => f64::from(i8::MAX),
        "UInt16" => f64::from(u16::MAX),
        "Int16" => f64::from(i16::MAX),
        "UInt32" => f64::from(u32::MAX),
        "Int32" => f64::from(i32::MAX),
        "UInt64" => u64::MAX as f64,
        "Int64" => i64::MAX as f64,
        "Float32" | "Float64" => 1.0,
        _ => 255.0,
    }
}

impl Stretch {
    fn estimate(values: &[f64]) -> Option<Self> {
        const MAX_SAMPLES: usize = 65_536;

        let stride = values.len().div_ceil(MAX_SAMPLES).max(1);
        let mut samples: Vec<f64> = values
            .chunks(stride)
            .enumerate()
            .filter_map(|(index, group)| {
                let value = group[index % group.len()];
                value.is_finite().then_some(value)
            })
            .collect();
        if samples.is_empty() {
            // Sparse valid data can miss every sample. Find its extent before giving up.
            let low = values
                .iter()
                .copied()
                .filter(|value| value.is_finite())
                .reduce(f64::min)?;
            let high = values
                .iter()
                .copied()
                .filter(|value| value.is_finite())
                .reduce(f64::max)?;
            return Some(Self::Range { low, high });
        }
        samples.sort_unstable_by(f64::total_cmp);
        let tail = samples.len() / 50;
        Some(Self::Range {
            low: samples[tail],
            high: samples[samples.len() - 1 - tail],
        })
    }

    fn byte(self, value: f64) -> u8 {
        let Self::Range { low, high } = self else {
            return value.round().clamp(0.0, 255.0) as u8;
        };
        if high == low && value == low {
            return 128;
        }
        if value <= low {
            return 0;
        }
        if value >= high {
            return 255;
        }
        let span = high - low;
        let fraction = if span.is_finite() {
            (value - low) / span
        } else {
            (value * 0.5 - low * 0.5) / (high * 0.5 - low * 0.5)
        };
        (fraction * 255.0).round() as u8
    }
}

pub struct Viewport {
    raster: [u32; 2],
    canvas: [f64; 2],
    origin: [f64; 2],
    scale: f64,
    fitting: bool,
}

impl Viewport {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            raster: [width, height],
            canvas: [0.0; 2],
            origin: [0.0; 2],
            scale: 1.0,
            fitting: true,
        }
    }

    pub fn fit(&mut self, canvas: [f32; 2]) {
        self.canvas = canvas.map(canvas_dimension);
        self.fitting = true;
        self.scale = self.fit_scale().unwrap_or(1.0);
        self.origin = [
            (self.canvas[0] - f64::from(self.raster[0]) * self.scale) * 0.5,
            (self.canvas[1] - f64::from(self.raster[1]) * self.scale) * 0.5,
        ];
    }

    pub fn resize(&mut self, canvas: [f32; 2]) {
        if self.fitting {
            self.fit(canvas);
        } else {
            let next = canvas.map(canvas_dimension);
            self.origin[0] += (next[0] - self.canvas[0]) * 0.5;
            self.origin[1] += (next[1] - self.canvas[1]) * 0.5;
            self.canvas = next;
        }
    }

    pub fn zoom_at(&mut self, point: [f32; 2], factor: f32) {
        let Some(fit_scale) = self.fit_scale() else {
            return;
        };
        if !factor.is_finite() || factor <= 0.0 || !point.iter().all(|value| value.is_finite()) {
            return;
        }
        let limit = (fit_scale * 32.0).max(128.0).min(f64::from(f32::MAX));
        let next = (self.scale * f64::from(factor)).clamp(fit_scale / 16.0, limit);
        if next == self.scale {
            return;
        }
        let ratio = next / self.scale;
        for (origin, anchor) in self.origin.iter_mut().zip(point.map(f64::from)) {
            *origin = anchor + (*origin - anchor) * ratio;
        }
        self.scale = next;
        self.fitting = false;
    }

    pub fn pan(&mut self, delta: [f32; 2]) {
        if delta == [0.0, 0.0]
            || !delta.iter().all(|value| value.is_finite())
            || self.fit_scale().is_none()
        {
            return;
        }
        self.origin[0] += f64::from(delta[0]);
        self.origin[1] += f64::from(delta[1]);
        self.fitting = false;
    }

    pub fn zoom(&self) -> f32 {
        self.scale as f32
    }

    pub fn window(&self) -> Option<RasterWindow> {
        let x = self.visible_axis(0)?;
        let y = self.visible_axis(1)?;
        Some(RasterWindow {
            x: x.start,
            y: y.start,
            width: x.end - x.start,
            height: y.end - y.start,
        })
    }

    pub fn rect_for_window(&self, window: RasterWindow) -> ([f32; 2], [f32; 2]) {
        let x = f64::from(window.x);
        let y = f64::from(window.y);
        (
            [
                (self.origin[0] + x * self.scale) as f32,
                (self.origin[1] + y * self.scale) as f32,
            ],
            [
                (self.origin[0] + (x + f64::from(window.width)) * self.scale) as f32,
                (self.origin[1] + (y + f64::from(window.height)) * self.scale) as f32,
            ],
        )
    }

    pub fn request(&self, bands: Vec<usize>) -> Option<ReadRequest> {
        const MAX_EDGE: f64 = 2048.0;
        const MAX_PIXELS: f64 = 2_097_152.0;

        if bands.is_empty() {
            return None;
        }
        let window = self.window()?;
        let width = f64::from(window.width);
        let height = f64::from(window.height);
        let scale = self
            .scale
            .min(1.0)
            .min(MAX_EDGE / width.max(height))
            .min((MAX_PIXELS / (width * height)).sqrt());
        Some(ReadRequest {
            window,
            width: (width * scale).floor().max(1.0) as u32,
            height: (height * scale).floor().max(1.0) as u32,
            bands,
        })
    }

    fn fit_scale(&self) -> Option<f64> {
        if self.canvas.contains(&0.0) || self.raster.contains(&0) {
            return None;
        }
        Some(
            (self.canvas[0] / f64::from(self.raster[0]))
                .min(self.canvas[1] / f64::from(self.raster[1])),
        )
    }

    fn visible_axis(&self, axis: usize) -> Option<std::ops::Range<u32>> {
        let limit = f64::from(self.raster[axis]);
        let origin = self.origin[axis];
        let start = (-origin / self.scale).clamp(0.0, limit);
        let end = ((self.canvas[axis] - origin) / self.scale).clamp(0.0, limit);
        (end > start).then(|| start.floor() as u32..end.ceil() as u32)
    }
}

fn canvas_dimension(value: f32) -> f64 {
    if value.is_finite() {
        f64::from(value.max(0.0))
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band(role: BandRole, data_type: &str) -> BandInfo {
        BandInfo {
            name: String::new(),
            data_type: data_type.into(),
            role,
            is_byte: data_type == "Byte",
            palette: None,
        }
    }

    fn row(bands: Vec<Vec<f64>>) -> RasterPixels {
        RasterPixels {
            width: bands[0].len() as u32,
            height: 1,
            bands,
        }
    }

    #[test]
    fn original_uses_channel_roles_and_makes_masked_pixels_transparent() {
        let mapping = ColorMapping::for_bands(
            &[
                band(BandRole::Alpha, "Byte"),
                band(BandRole::Blue, "Byte"),
                band(BandRole::Red, "Byte"),
                band(BandRole::Green, "Byte"),
            ],
            DisplayMode::Original,
        );
        assert_eq!(mapping.bands(), &[2, 3, 1, 0]);
        let pixels = row(vec![
            vec![21.0, f64::NAN],
            vec![77.0, 77.0],
            vec![144.0, 144.0],
            vec![64.0, 64.0],
        ]);
        assert_eq!(
            mapping.render(&pixels).unwrap(),
            [21, 77, 144, 64, 0, 0, 0, 0]
        );
    }

    #[test]
    fn original_palette_preserves_entries_and_masks_invalid_indices() {
        let mut indexed = band(BandRole::Palette, "Byte");
        indexed.palette = Some(vec![[1, 2, 3, 0], [9, 8, 7, 128]]);
        let mapping = ColorMapping::for_bands(&[indexed], DisplayMode::Original);
        let pixels = row(vec![vec![1.0, 0.0, 2.0, 0.5, f64::NAN]]);
        assert_eq!(
            mapping.render(&pixels).unwrap(),
            [9, 8, 7, 128, 1, 2, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn explicit_composite_reads_repeated_channels_once_and_preserves_alpha() {
        let mapping = ColorMapping::for_bands(
            &[
                band(BandRole::Other, "Byte"),
                band(BandRole::Alpha, "UInt16"),
                band(BandRole::Other, "Byte"),
            ],
            DisplayMode::Composite {
                red: 2,
                green: 0,
                blue: 2,
            },
        );
        assert_eq!(mapping.bands(), &[2, 0, 1]);
        let pixels = row(vec![vec![46.0], vec![200.0], vec![32_768.0]]);
        assert_eq!(mapping.render(&pixels).unwrap(), [46, 200, 46, 128]);
    }

    #[test]
    fn selecting_the_alpha_band_exposes_its_values_as_grayscale() {
        let mapping = ColorMapping::for_bands(
            &[band(BandRole::Gray, "Byte"), band(BandRole::Alpha, "Byte")],
            DisplayMode::Single(1),
        );
        assert_eq!(mapping.bands(), &[1]);
        let pixels = row(vec![vec![0.0, 120.0]]);
        assert_eq!(
            mapping.render(&pixels).unwrap(),
            [0, 0, 0, 255, 120, 120, 120, 255]
        );
    }

    #[test]
    fn stretch_is_needed_only_when_displaying_nonbyte_numeric_channels() {
        let mut indexed = band(BandRole::Palette, "UInt16");
        indexed.palette = Some(vec![[1, 2, 3, 255]]);
        let bands = [
            indexed,
            band(BandRole::Gray, "Byte"),
            band(BandRole::Alpha, "UInt16"),
        ];
        assert!(!ColorMapping::for_bands(&bands, DisplayMode::Original).uses_stretch());
        assert!(!ColorMapping::for_bands(&bands, DisplayMode::Single(1)).uses_stretch());
        assert!(ColorMapping::for_bands(&bands, DisplayMode::Single(0)).uses_stretch());
    }

    #[test]
    fn original_skips_alpha_when_falling_back_to_the_first_three_ordinary_bands() {
        let mapping = ColorMapping::for_bands(
            &[
                band(BandRole::Other, "Byte"),
                band(BandRole::Alpha, "Byte"),
                band(BandRole::Other, "Byte"),
                band(BandRole::Other, "Byte"),
                band(BandRole::Other, "Byte"),
            ],
            DisplayMode::Original,
        );
        assert_eq!(mapping.bands(), &[0, 2, 3, 1]);
    }

    #[test]
    fn fit_preview_defines_a_reusable_stretch_with_outliers_clipped() {
        let mut mapping =
            ColorMapping::for_bands(&[band(BandRole::Gray, "Int16")], DisplayMode::Original);
        let mut preview = vec![-20_000.0, 30_000.0];
        preview.extend((0..100).map(|value| f64::from(value) - 50.0));
        mapping.prepare(&row(vec![preview])).unwrap();
        let viewport = row(vec![vec![-49.0, -25.0, 48.0, f64::NAN]]);
        assert_eq!(
            mapping.render(&viewport).unwrap(),
            [
                0, 0, 0, 255, 63, 63, 63, 255, 255, 255, 255, 255, 0, 0, 0, 0
            ]
        );
    }

    #[test]
    fn constant_float_band_remains_visible_and_nonfinite_values_are_transparent() {
        let mapping =
            ColorMapping::for_bands(&[band(BandRole::Gray, "Float64")], DisplayMode::Original);
        let pixels = row(vec![vec![8.0, f64::INFINITY, 8.0]]);
        assert_eq!(
            mapping.render(&pixels).unwrap(),
            [128, 128, 128, 255, 0, 0, 0, 0, 128, 128, 128, 255]
        );
    }

    #[test]
    fn oversized_float_span_can_still_show_its_midpoint() {
        let mapping =
            ColorMapping::for_bands(&[band(BandRole::Gray, "Float64")], DisplayMode::Original);
        let pixels = row(vec![vec![-f64::MAX, 0.0, f64::MAX]]);
        assert_eq!(
            mapping.render(&pixels).unwrap(),
            [0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255]
        );
    }

    #[test]
    fn malformed_band_lengths_return_an_error() {
        let mapping =
            ColorMapping::for_bands(&[band(BandRole::Gray, "Byte")], DisplayMode::Original);
        let pixels = RasterPixels {
            width: 2,
            height: 2,
            bands: vec![vec![8.0, 9.0]],
        };
        assert!(mapping.render(&pixels).is_err());
    }

    #[test]
    fn fit_centers_the_raster_and_tracks_canvas_resizes() {
        let mut viewport = Viewport::new(800, 400);
        viewport.fit([400.0, 400.0]);
        let window = viewport.window().unwrap();
        assert_eq!(viewport.zoom(), 0.5);
        assert_eq!(
            (window.x, window.y, window.width, window.height),
            (0, 0, 800, 400)
        );
        assert_eq!(
            viewport.rect_for_window(window),
            ([0.0, 100.0], [400.0, 300.0])
        );
        viewport.resize([200.0, 200.0]);
        assert_eq!(
            viewport.rect_for_window(window),
            ([0.0, 50.0], [200.0, 150.0])
        );
    }

    #[test]
    fn zoom_keeps_the_cursor_anchor_and_manual_resize_keeps_the_center() {
        let mut viewport = Viewport::new(1000, 1000);
        viewport.fit([400.0, 400.0]);
        viewport.zoom_at([100.0, 150.0], 2.0);
        let point = RasterWindow {
            x: 250,
            y: 375,
            width: 1,
            height: 1,
        };
        assert_eq!(viewport.rect_for_window(point).0, [100.0, 150.0]);
        assert_eq!(viewport.zoom(), 0.8);
        viewport.resize([600.0, 300.0]);
        assert_eq!(viewport.rect_for_window(point).0, [200.0, 100.0]);
        assert_eq!(viewport.zoom(), 0.8);
    }

    #[test]
    fn the_visible_window_clips_to_the_raster_and_can_become_empty() {
        let mut viewport = Viewport::new(100, 100);
        viewport.fit([100.0, 100.0]);
        assert!(viewport.request(Vec::new()).is_none());
        viewport.zoom_at([0.0, 0.0], 2.0);
        viewport.pan([-11.0, 20.0]);
        let window = viewport.window().unwrap();
        assert_eq!(
            (window.x, window.y, window.width, window.height),
            (5, 0, 51, 40)
        );
        viewport.pan([200.0, 0.0]);
        assert!(viewport.window().is_none());
    }

    #[test]
    fn large_preview_bounds_output_pixels_and_keeps_window_and_aspect() {
        let mut viewport = Viewport::new(40_000, 20_000);
        viewport.fit([10_000.0, 10_000.0]);
        let request = viewport.request(vec![2, 0]).unwrap();
        assert_eq!(
            (request.window.width, request.window.height),
            (40_000, 20_000)
        );
        assert_eq!(request.width, 2 * request.height);
        assert!(request.width * request.height <= 2_097_152);
        assert_eq!(request.bands, [2, 0]);
    }
}
