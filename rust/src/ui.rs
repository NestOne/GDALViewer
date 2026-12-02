use std::mem;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use egui::collapsing_header::CollapsingState;
use egui::{
    self, Align, Button, Color32, ColorImage, ComboBox, FontId, Frame, Label, Layout, Margin,
    Popup, Rect, Response, RichText, ScrollArea, Sense, Stroke, TextureFilter, TextureHandle,
    TextureOptions, TextureWrapMode, Theme, Ui, UiBuilder, Vec2, pos2, vec2,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::i18n::Language;
use crate::metadata::{self, band_name, file_name};
use crate::preferences::Preferences;
use crate::raster::{BandRole, RasterInfo, RasterPixels, RasterReader, RasterWindow, ReadRequest};
use crate::render::{ColorMapping, DisplayMode, Viewport};

const RASTER_EXTENSIONS: &[&str] = &["tif", "tiff", "img"];
const RASTER_FILTER: TextureOptions = TextureOptions {
    magnification: TextureFilter::Nearest,
    minification: TextureFilter::Linear,
    ..TextureOptions::LINEAR
};
const CHECKERBOARD_FILTER: TextureOptions = TextureOptions {
    wrap_mode: TextureWrapMode::Repeat,
    ..TextureOptions::NEAREST
};

struct Palette {
    canvas: Color32,
    chrome: Color32,
    panel: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    accent_ink: Color32,
    error: Color32,
    control: Color32,
    hover: Color32,
    hover_border: Color32,
    selection: Color32,
    checkerboard: [Color32; 2],
}

impl Palette {
    const DARK: Self = Self {
        canvas: Color32::from_rgb(15, 19, 24),
        chrome: Color32::from_rgb(24, 29, 36),
        panel: Color32::from_rgb(26, 32, 40),
        border: Color32::from_rgb(49, 59, 72),
        text: Color32::from_rgb(233, 239, 246),
        muted: Color32::from_rgb(169, 182, 197),
        accent: Color32::from_rgb(113, 215, 195),
        accent_ink: Color32::from_rgb(12, 39, 34),
        error: Color32::from_rgb(255, 169, 155),
        control: Color32::from_rgb(34, 42, 52),
        hover: Color32::from_rgb(47, 57, 70),
        hover_border: Color32::from_rgb(93, 113, 132),
        selection: Color32::from_rgb(29, 76, 68),
        checkerboard: [Color32::from_rgb(35, 43, 54), Color32::from_rgb(49, 59, 72)],
    };
    const LIGHT: Self = Self {
        canvas: Color32::from_rgb(233, 240, 246),
        chrome: Color32::from_rgb(246, 249, 252),
        panel: Color32::WHITE,
        border: Color32::from_rgb(204, 215, 225),
        text: Color32::from_rgb(25, 41, 57),
        muted: Color32::from_rgb(77, 96, 114),
        accent: Color32::from_rgb(15, 104, 94),
        accent_ink: Color32::WHITE,
        error: Color32::from_rgb(161, 43, 55),
        control: Color32::from_rgb(233, 240, 246),
        hover: Color32::from_rgb(223, 238, 236),
        hover_border: Color32::from_rgb(99, 124, 141),
        selection: Color32::from_rgb(200, 231, 226),
        checkerboard: [
            Color32::from_rgb(222, 232, 241),
            Color32::from_rgb(198, 211, 224),
        ],
    };

    fn for_theme(theme: Theme) -> &'static Self {
        match theme {
            Theme::Dark => &Self::DARK,
            Theme::Light => &Self::LIGHT,
        }
    }

    fn checkerboard_image(&self) -> ColorImage {
        let [light, dark] = self.checkerboard;
        ColorImage::new([2, 2], vec![light, dark, dark, light])
    }
}

pub struct ViewerApp {
    preferences: Preferences,
    worker: std::result::Result<Worker, String>,
    document: u64,
    opening: Option<PathBuf>,
    open_error: Option<String>,
    info: Option<RasterInfo>,
    selection: BandSelection,
    bands: Vec<usize>,
    viewport: Option<Viewport>,
    canvas_pixels: Vec2,
    fit_requested: bool,
    preview_key: Option<PreviewKey>,
    preview_revision: u64,
    reading: bool,
    preview_error: Option<String>,
    texture: Option<RasterTexture>,
    checkerboard: TextureHandle,
    benchmark: Benchmark,
    dialog: Option<FileDialog>,
    export_notice: Option<Result<PathBuf, String>>,
}

enum FileDialog {
    Open,
    Export,
}

impl ViewerApp {
    pub fn new(
        ctx: &egui::Context,
        initial_path: Option<PathBuf>,
        preferences: Preferences,
    ) -> Self {
        configure_style(ctx, Theme::Dark);
        configure_style(ctx, Theme::Light);
        apply_theme(ctx, preferences.theme);
        let checkerboard = ctx.load_texture(
            "NoData checkerboard",
            Palette::for_theme(preferences.theme).checkerboard_image(),
            CHECKERBOARD_FILTER,
        );
        let worker = Worker::spawn(ctx.clone());
        let mut app = Self {
            preferences,
            open_error: worker.as_ref().err().cloned(),
            worker,
            document: 0,
            opening: None,
            info: None,
            selection: BandSelection::default(),
            bands: Vec::new(),
            viewport: None,
            canvas_pixels: Vec2::ZERO,
            fit_requested: false,
            preview_key: None,
            preview_revision: 0,
            reading: false,
            preview_error: None,
            texture: None,
            checkerboard,
            benchmark: Benchmark::Idle,
            dialog: None,
            export_notice: None,
        };
        if let Some(path) = initial_path {
            app.change_document(Some(path));
        }
        app
    }

    fn palette(&self) -> &'static Palette {
        Palette::for_theme(self.preferences.theme)
    }

    fn update_preferences(&mut self, ctx: &egui::Context, preferences: Preferences) {
        if self.preferences.theme != preferences.theme {
            apply_theme(ctx, preferences.theme);
            self.checkerboard.set(
                Palette::for_theme(preferences.theme).checkerboard_image(),
                CHECKERBOARD_FILTER,
            );
            Preferences::save_theme(preferences.theme);
            ctx.request_repaint();
        }
        if self.preferences.language != preferences.language {
            crate::install_fonts(ctx, preferences.language);
            Preferences::save_language(preferences.language);
            ctx.request_repaint();
        }
        self.preferences = preferences;
    }

    fn change_document(&mut self, path: Option<PathBuf>) {
        let worker = match &self.worker {
            Ok(worker) => worker,
            Err(error) => {
                self.open_error = Some(error.clone());
                return;
            }
        };
        self.document = self.document.wrapping_add(1);
        self.opening = path.clone();
        self.open_error = None;
        self.info = None;
        self.selection = BandSelection::default();
        self.bands.clear();
        self.viewport = None;
        self.fit_requested = false;
        self.preview_key = None;
        self.reading = false;
        self.preview_error = None;
        self.texture = None;
        self.benchmark = Benchmark::Idle;
        self.export_notice = None;
        worker.change_document(self.document, path);
    }

    fn open_dialog(&mut self, parent: &(impl HasWindowHandle + HasDisplayHandle)) {
        let language = self.preferences.language;
        let mut dialog = rfd::FileDialog::new()
            .set_parent(parent)
            .set_title(language.tr("打开栅格文件"))
            .add_filter("GeoTIFF / ERDAS IMG / ENVI", RASTER_EXTENSIONS)
            .add_filter(language.tr("所有文件"), &["*"]);
        if let Some(directory) = self.info.as_ref().and_then(|info| info.path.parent()) {
            dialog = dialog.set_directory(directory);
        }
        if let Some(path) = dialog.pick_file() {
            self.change_document(Some(path));
        }
    }

    fn export_dialog(&mut self, parent: &(impl HasWindowHandle + HasDisplayHandle)) {
        let Some(info) = &self.info else { return };
        self.export_notice = None;
        let language = self.preferences.language;
        let mut dialog = rfd::FileDialog::new()
            .set_parent(parent)
            .set_title(language.tr("选择元数据导出目录"));
        if let Some(directory) = info.path.parent() {
            dialog = dialog.set_directory(directory);
        }
        if let Some(directory) = dialog.pick_folder() {
            self.export_notice = Some(
                metadata::export(info, language, &directory).map_err(|error| error.to_string()),
            );
        }
    }

    fn take_results(&mut self, ctx: &egui::Context) {
        let Ok(worker) = &self.worker else { return };
        let results = worker.take_results();
        if let Some(result) = results
            .document
            .filter(|result| result.document == self.document)
        {
            self.opening = None;
            match result.outcome {
                Ok(info) => {
                    self.selection = BandSelection::for_raster(&info);
                    if info.preview_allowed() {
                        self.bands = ColorMapping::for_mode(&info, self.selection.mode())
                            .bands()
                            .to_vec();
                        self.viewport = Some(Viewport::new(info.width, info.height));
                        self.fit_requested = true;
                    }
                    self.info = Some(info);
                }
                Err(error) => self.open_error = Some(error),
            }
        }
        if let Some(result) = results.preview.filter(|result| {
            result.document == self.document && result.revision == self.preview_revision
        }) {
            self.reading = false;
            match result.image {
                Ok(image) => {
                    self.preview_error = None;
                    if let Some(texture) = &mut self.texture {
                        texture.image.set(image, RASTER_FILTER);
                        texture.window = result.window;
                    } else {
                        self.texture = Some(RasterTexture {
                            image: ctx.load_texture("Raster preview", image, RASTER_FILTER),
                            window: result.window,
                        });
                    }
                }
                Err(error) => self.preview_error = Some(error),
            }
        }
        if let Some(result) = results
            .benchmark
            .filter(|result| result.document == self.document)
        {
            self.benchmark = match result.outcome {
                Ok(sample) => Benchmark::Finished(sample),
                Err(error) => Benchmark::Failed(error),
            };
        }
    }

    fn cancel_preview(&mut self) {
        self.preview_key = None;
        self.preview_revision = self.preview_revision.wrapping_add(1);
        self.reading = false;
        self.preview_error = None;
        if let Ok(worker) = &self.worker {
            worker.set_preview(self.preview_revision, None);
        }
    }

    fn request_preview(&mut self, ctx: &egui::Context) {
        let Some(viewport) = self.viewport.as_ref() else {
            return;
        };
        let Some(request) = viewport.request(self.bands.clone()) else {
            if self.preview_key.is_some() {
                self.cancel_preview();
            }
            return;
        };
        let mode = self.selection.mode();
        let key = PreviewKey {
            window: request.window,
            output: [request.width, request.height],
            mode,
        };
        if self.preview_key == Some(key) {
            return;
        }
        let Ok(worker) = &self.worker else { return };
        self.preview_key = Some(key);
        self.preview_revision = self.preview_revision.wrapping_add(1);
        self.preview_error = None;
        self.reading = true;
        let job = PreviewJob {
            document: self.document,
            revision: self.preview_revision,
            request,
            mode,
        };
        worker.set_preview(self.preview_revision, Some(job));
        ctx.request_repaint();
    }

    fn request_benchmark(&mut self) {
        let (Some(info), Ok(worker)) = (&self.info, &self.worker) else {
            return;
        };
        let output = benchmark_output(self.canvas_pixels);
        let job = BenchmarkJob {
            document: self.document,
            path: info.path.clone(),
            window: RasterWindow {
                x: 0,
                y: 0,
                width: (info.width / 3).max(1),
                height: (info.height / 3).max(1),
            },
            output,
            mode: self.selection.mode(),
        };
        worker.set_benchmark(job);
        self.benchmark = Benchmark::Running;
    }

    fn toolbar(&mut self, ctx: &egui::Context) -> Preferences {
        let mut preferences = self.preferences;
        let language = preferences.language;
        let palette = self.palette();
        let rtl = language.rtl();
        egui::TopBottomPanel::top("toolbar")
            .exact_height(80.0)
            .frame(
                Frame::new()
                    .fill(palette.chrome)
                    .inner_margin(Margin::symmetric(14, 6)),
            )
            .show(ctx, |ui| {
                let row_size = vec2(ui.available_width(), ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(row_size, horizontal_layout(rtl, Align::Center), |ui| {
                    ui.label(
                        RichText::new(language.text("N's 栅格查看器"))
                            .size(17.0)
                            .strong(),
                    );
                    ui.with_layout(horizontal_layout(!rtl, Align::Center), |ui| {
                        language_picker(ui, &mut preferences.language);
                        theme_picker(ui, language, &mut preferences.theme, palette);
                    });
                });
                ui.allocate_ui_with_layout(row_size, horizontal_layout(rtl, Align::Center), |ui| {
                    self.file_actions(ui, language, palette);
                });
            });
        preferences
    }

    fn file_actions(&mut self, ui: &mut Ui, language: Language, palette: &Palette) {
        let open = ui.add(primary_button(language.text("打开文件"), palette));
        if hover_text(open, language, language.tr("打开文件（Ctrl+O）")).clicked() {
            self.dialog = Some(FileDialog::Open);
        }
        if ui
            .add_enabled(
                self.info.is_some(),
                Button::new(language.text("导出元数据")),
            )
            .clicked()
        {
            self.dialog = Some(FileDialog::Export);
        }
        if ui
            .add_enabled(
                self.info.is_some() || self.opening.is_some(),
                Button::new(language.text("关闭文件")),
            )
            .clicked()
        {
            self.change_document(None);
        }
        if let Some(path) = self
            .info
            .as_ref()
            .map(|info| &info.path)
            .or(self.opening.as_ref())
        {
            ui.with_layout(horizontal_layout(!language.rtl(), Align::Center), |ui| {
                let display_name = crate::bidi::display(&file_name(path), false);
                let name = ui.add(
                    Label::new(RichText::new(display_name).strong())
                        .truncate()
                        .show_tooltip_when_elided(false),
                );
                name.on_hover_ui(|ui| {
                    let path = wrapped_text(ui, &path.to_string_lossy(), false);
                    ui.add(Label::new(path).wrap().halign(Align::Min));
                });
            });
        }
    }

    fn status_bar(&self, ctx: &egui::Context) {
        let language = self.preferences.language;
        let palette = self.palette();
        egui::TopBottomPanel::bottom("status")
            .exact_height(33.0)
            .frame(
                Frame::new()
                    .fill(palette.chrome)
                    .inner_margin(Margin::symmetric(14, 4)),
            )
            .show(ctx, |ui| {
                ui.with_layout(horizontal_layout(language.rtl(), Align::Center), |ui| {
                    self.status_message(ui, language, palette);
                    ui.with_layout(horizontal_layout(!language.rtl(), Align::Center), |ui| {
                        if let Some(viewport) = &self.viewport {
                            let zoom = viewport.zoom() * 100.0;
                            let decimals = if zoom < 10.0 { 2 } else { 0 };
                            let indicator =
                                ui.label(RichText::new(format!("{zoom:.decimals$}%")).strong());
                            hover_text(indicator, language, language.tr("屏幕像素与栅格像素之比"));
                            ui.separator();
                        }
                        if let Some(info) = &self.info {
                            ui.label(
                                RichText::new(format!("{} × {} px", info.width, info.height))
                                    .color(palette.muted),
                            );
                            ui.separator();
                            ui.label(RichText::new(&info.format).color(palette.muted));
                        }
                    });
                });
            });
    }

    fn status_message(&self, ui: &mut Ui, language: Language, palette: &Palette) {
        if self.opening.is_some() || self.reading {
            ui.spinner();
            let message = if self.opening.is_some() {
                "正在打开文件"
            } else {
                "正在读取预览"
            };
            ui.label(RichText::new(language.text(message)).color(palette.muted));
        } else if let Some(error) = &self.open_error {
            let indicator = ui.label(RichText::new(language.text("打开失败")).color(palette.error));
            hover_text(
                indicator,
                language,
                crate::diagnostics::localize(language, error),
            );
        } else if let Some(notice) = &self.export_notice {
            let (message, color, detail) = match notice {
                Ok(path) => (
                    language.format("元数据已导出 {0}", &[&file_name(path)]),
                    palette.accent,
                    path.to_string_lossy().into_owned(),
                ),
                Err(error) => (
                    language.text("元数据导出失败"),
                    palette.error,
                    error.clone(),
                ),
            };
            let indicator = ui.add(Label::new(RichText::new(message).color(color)).truncate());
            hover_text(indicator, language, detail);
        } else if let Some(error) = &self.preview_error {
            let indicator = ui.label(
                RichText::new(language.text("预览读取失败，按 F 重试")).color(palette.error),
            );
            hover_text(
                indicator,
                language,
                crate::diagnostics::localize(language, error),
            );
        } else if let Some(info) = &self.info {
            if !info.preview_allowed() {
                let indicator =
                    ui.label(RichText::new(language.text("仅元数据")).color(palette.muted));
                hover_text(indicator, language, language.tr(METADATA_ONLY_REASON));
            } else if self.preview_key.is_none() {
                ui.label(RichText::new(language.text("视图位于栅格范围外")).color(palette.muted));
            } else {
                ui.label(RichText::new(language.text("就绪")).color(palette.accent));
            }
        } else {
            ui.label(RichText::new(language.text("未打开文件")).color(palette.muted));
        }
    }

    fn metadata_panel(&self, ctx: &egui::Context) {
        let width = ctx.content_rect().width();
        let language = self.preferences.language;
        let palette = self.palette();
        let panel = if language.rtl() {
            egui::SidePanel::right("metadata")
        } else {
            egui::SidePanel::left("metadata")
        };
        panel
            .default_width(width * 0.56)
            .width_range(300.0..=(width - 280.0).max(300.0))
            .resizable(true)
            .frame(
                Frame::new()
                    .fill(palette.panel)
                    .inner_margin(Margin::symmetric(15, 13)),
            )
            .show(ctx, |ui| {
                ui.with_layout(Layout::top_down(leading_alignment(language)), |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new(language.text("栅格元数据"))
                            .size(19.0)
                            .strong(),
                    );
                    ui.separator();
                    let Some(info) = &self.info else {
                        let label = if self.opening.is_some() {
                            "正在读取元数据…"
                        } else {
                            "打开栅格文件后查看元数据"
                        };
                        let text = wrapped_text(ui, language.tr(label), language.rtl());
                        ui.add(Label::new(RichText::new(text).color(palette.muted)).wrap());
                        return;
                    };
                    ScrollArea::vertical()
                        .id_salt(("raster metadata", self.document))
                        .auto_shrink([false, false])
                        .show(ui, |ui| show_metadata(ui, language, info));
                });
            });
    }

    fn preview_controls(&mut self, ui: &mut Ui) {
        let language = self.preferences.language;
        Frame::new()
            .fill(self.palette().chrome)
            .inner_margin(Margin::symmetric(15, 8))
            .show(ui, |ui| {
                ui.with_layout(Layout::top_down(leading_alignment(language)), |ui| {
                    ui.set_min_width(ui.available_width());
                    section_heading(ui, language.text("影像预览"));
                    let Some(info) = self.info.as_ref().filter(|info| info.preview_allowed())
                    else {
                        return;
                    };
                    let prior_mode = self.selection.mode();
                    self.selection.show(ui, language, info);
                    let mode = self.selection.mode();
                    if mode != prior_mode {
                        self.bands = ColorMapping::for_mode(info, mode).bands().to_vec();
                        self.cancel_preview();
                        self.texture = None;
                    }
                });
            });
    }

    fn preview_actions(&mut self, ui: &mut Ui) {
        let language = self.preferences.language;
        let palette = self.palette();
        ui.with_layout(horizontal_layout(language.rtl(), Align::Center), |ui| {
            let fit_label = language.text("适合窗口");
            let benchmark_label = language.text("读取测速");
            let font = egui::TextStyle::Button.resolve(ui.style());
            let height = ui.spacing().interact_size.y;
            let padding = ui.spacing().button_padding.x * 2.0;
            let [fit_width, benchmark_width] = ui.fonts_mut(|fonts| {
                [&fit_label, &benchmark_label].map(|label| {
                    fonts
                        .layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE)
                        .size()
                        .x + padding
                })
            });
            let buttons_width = (ui.available_width() - 78.0 - 2.0 * ui.spacing().item_spacing.x)
                .max(0.0);
            let scale = (buttons_width / (fit_width + benchmark_width)).min(1.0);
            let fit = ui.add_enabled_ui(self.viewport.is_some(), |ui| {
                ui.add_sized([fit_width * scale, height], Button::new(fit_label).truncate())
            }).inner;
            if hover_text(fit, language, language.tr("将栅格居中并适合窗口（F）")).clicked() {
                self.fit_requested = true;
            }

            let can_benchmark = self.viewport.is_some()
                && self.canvas_pixels.x >= 1.0
                && self.canvas_pixels.y >= 1.0
                && !matches!(self.benchmark, Benchmark::Running);
            let benchmark = ui.add_enabled_ui(can_benchmark, |ui| {
                ui.add_sized([benchmark_width * scale, height], Button::new(benchmark_label).truncate())
            }).inner;
            if hover_text(
                benchmark,
                language,
                language.tr("按当前波段模式，采样栅格左上角宽、高各约三分之一的窗口，按预览区尺寸生成图像。计时包含重新打开文件、读取采样、必要的色阶拉伸以及生成预览图像。"),
            )
            .clicked()
            {
                self.request_benchmark();
            }
            self.benchmark_result(ui, language, palette);
        });
    }

    fn benchmark_result(&self, ui: &mut Ui, language: Language, palette: &Palette) {
        match &self.benchmark {
            Benchmark::Idle => {}
            Benchmark::Running => {
                ui.add(
                    Label::new(RichText::new(language.text("测速中")).color(palette.muted))
                        .truncate(),
                );
            }
            Benchmark::Finished(sample) => {
                let time = duration_text(sample.elapsed);
                let indicator = ui.label(RichText::new(&time).color(palette.accent).strong());
                indicator.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Label,
                        true,
                        language.format_logical("测速 {0}", &[&time]),
                    )
                });
                let detail = language.format_logical(
                    "左上角 {0} × {1} px → {2} × {3} px",
                    &[
                        &sample.window.width.to_string(),
                        &sample.window.height.to_string(),
                        &sample.output[0].to_string(),
                        &sample.output[1].to_string(),
                    ],
                );
                hover_text(indicator, language, detail);
            }
            Benchmark::Failed(error) => {
                let indicator = ui.add(
                    Label::new(RichText::new(language.text("测速失败")).color(palette.error))
                        .truncate(),
                );
                hover_text(
                    indicator,
                    language,
                    crate::diagnostics::localize(language, error),
                );
            }
        }
    }

    fn canvas(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(Frame::new().fill(self.palette().canvas))
            .show(ctx, |ui| {
                self.preview_controls(ui);
                egui::TopBottomPanel::bottom("image preview actions")
                    .exact_height(ui.spacing().interact_size.y + 12.0)
                    .frame(
                        Frame::new()
                            .fill(self.palette().chrome)
                            .inner_margin(Margin::symmetric(12, 6)),
                    )
                    .show_inside(ui, |ui| self.preview_actions(ui));
                let sense = if self.viewport.is_some() {
                    Sense::drag()
                } else {
                    Sense::hover()
                };
                let (rect, response) = ui.allocate_exact_size(ui.available_size(), sense);
                let pixels_per_point = ctx.pixels_per_point();
                self.canvas_pixels = rect.size() * pixels_per_point;
                if let Some(viewport) = &mut self.viewport {
                    let size = [self.canvas_pixels.x, self.canvas_pixels.y];
                    viewport.resize(size);
                    if mem::take(&mut self.fit_requested) {
                        viewport.fit(size);
                        if self.preview_error.is_some() {
                            self.preview_key = None;
                        }
                    }
                    if response.dragged_by(egui::PointerButton::Primary)
                        || response.dragged_by(egui::PointerButton::Middle)
                    {
                        let delta = response.drag_delta() * pixels_per_point;
                        viewport.pan([delta.x, delta.y]);
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    } else if response.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::Grab);
                    }
                    if response.hovered() {
                        let (pointer, scroll, pinch) = ui.input(|input| {
                            (
                                input.pointer.hover_pos(),
                                input.smooth_scroll_delta.y,
                                input.zoom_delta(),
                            )
                        });
                        if let Some(pointer) = pointer {
                            let factor = (scroll * 0.005).clamp(-1.0, 1.0).exp() * pinch;
                            if (factor - 1.0).abs() > f32::EPSILON {
                                let point = (pointer - rect.min) * pixels_per_point;
                                viewport.zoom_at([point.x, point.y], factor);
                            }
                        }
                    }
                    self.request_preview(ctx);
                }
                if let (Some(viewport), Some(texture)) = (&self.viewport, &self.texture) {
                    self.paint_raster(ui, rect, viewport, texture);
                } else {
                    self.canvas_message(ui, rect);
                }
            });
    }

    fn paint_raster(&self, ui: &Ui, canvas: Rect, viewport: &Viewport, raster: &RasterTexture) {
        let (start, end) = viewport.rect_for_window(raster.window);
        let pixels_per_point = ui.ctx().pixels_per_point();
        let rect = Rect::from_min_max(
            canvas.min + vec2(start[0], start[1]) / pixels_per_point,
            canvas.min + vec2(end[0], end[1]) / pixels_per_point,
        );
        let visible = canvas.intersect(rect);
        if !visible.is_positive() {
            return;
        }
        let painter = ui.painter_at(canvas);
        let tiles = Rect::from_min_max(
            pos2(
                (visible.min.x - canvas.min.x) / 24.0,
                (visible.min.y - canvas.min.y) / 24.0,
            ),
            pos2(
                (visible.max.x - canvas.min.x) / 24.0,
                (visible.max.y - canvas.min.y) / 24.0,
            ),
        );
        painter.image(self.checkerboard.id(), visible, tiles, Color32::WHITE);
        painter.image(
            raster.image.id(),
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    fn canvas_message(&mut self, ui: &mut Ui, canvas: Rect) {
        let language = self.preferences.language;
        let palette = self.palette();
        let width = (canvas.width() - 24.0).clamp(24.0, 500.0);
        let message = Rect::from_center_size(canvas.center(), vec2(width, 152.0));
        let mut ui = ui.new_child(
            UiBuilder::new()
                .max_rect(message)
                .layout(Layout::top_down(Align::Center)),
        );
        ui.set_clip_rect(ui.clip_rect().intersect(canvas));
        if let Some(path) = &self.opening {
            ui.spinner();
            message_title(&mut ui, language.text("正在打开文件"));
            message_text(&mut ui, &file_name(path), false);
        } else if let Some(error) = &self.open_error {
            message_title(&mut ui, language.text("无法打开文件"));
            message_text(
                &mut ui,
                &crate::diagnostics::localize(language, error),
                language.rtl(),
            );
            ui.add_space(4.0);
            if ui
                .add(primary_button(language.text("选择其他文件"), palette))
                .clicked()
            {
                self.dialog = Some(FileDialog::Open);
            }
        } else if let Some(error) = &self.preview_error {
            message_title(&mut ui, language.text("无法生成预览"));
            message_text(
                &mut ui,
                &crate::diagnostics::localize(language, error),
                language.rtl(),
            );
            ui.add_space(4.0);
            if ui.button(language.text("重试预览")).clicked() {
                self.cancel_preview();
                ui.ctx().request_repaint();
            }
        } else if let Some(info) = &self.info {
            if !info.preview_allowed() {
                message_title(&mut ui, language.text("仅查看元数据"));
                message_text(&mut ui, language.tr(METADATA_ONLY_REASON), language.rtl());
            } else if self.reading {
                ui.spinner();
                message_title(&mut ui, language.text("正在生成预览"));
            }
        } else {
            message_title(&mut ui, language.text("打开栅格文件"));
            message_text(
                &mut ui,
                language.tr("GeoTIFF（.tif、.tiff）、ERDAS IMG（.img）、ENVI（.img + .hdr）"),
                language.rtl(),
            );
            ui.add_space(6.0);
            if ui
                .add(primary_button(language.text("选择文件"), palette))
                .clicked()
            {
                self.dialog = Some(FileDialog::Open);
            }
            message_text(&mut ui, language.tr("也可将文件拖到窗口"), language.rtl());
        }
    }
}

impl ViewerApp {
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        parent: &(impl HasWindowHandle + HasDisplayHandle),
    ) {
        self.take_results(ctx);
        let (open, fit, dropped) = ctx.input_mut(|input| {
            (
                input.consume_key(egui::Modifiers::CTRL, egui::Key::O),
                input.consume_key(egui::Modifiers::NONE, egui::Key::F),
                mem::take(&mut input.raw.dropped_files)
                    .into_iter()
                    .find_map(|file| file.path),
            )
        });
        if open {
            self.dialog = Some(FileDialog::Open);
        }
        self.fit_requested |= fit && self.viewport.is_some();
        if let Some(path) = dropped {
            self.change_document(Some(path));
        }
        let preferences = self.toolbar(ctx);
        self.status_bar(ctx);
        self.metadata_panel(ctx);
        self.canvas(ctx);
        self.update_preferences(ctx, preferences);
        if let Some(dialog) = self.dialog.take() {
            match dialog {
                FileDialog::Open => self.open_dialog(parent),
                FileDialog::Export => self.export_dialog(parent),
            }
            ctx.request_repaint();
        }
    }
}

#[cfg(target_os = "linux")]
impl eframe::App for ViewerApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        Self::update(self, ctx, frame);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PreviewKey {
    window: RasterWindow,
    output: [u32; 2],
    mode: DisplayMode,
}

struct RasterTexture {
    image: TextureHandle,
    window: RasterWindow,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum BandMode {
    #[default]
    Original,
    Composite,
    Single,
}

impl BandMode {
    fn label(self) -> &'static str {
        match self {
            Self::Original => "原始显示",
            Self::Composite => "RGB 合成",
            Self::Single => "单波段",
        }
    }
}

#[derive(Default)]
struct BandSelection {
    kind: BandMode,
    rgb: [usize; 3],
    single: usize,
}

impl BandSelection {
    fn for_raster(info: &RasterInfo) -> Self {
        let max_index = info.bands.len().saturating_sub(1);
        let channel = |role, fallback: usize| {
            info.bands
                .iter()
                .position(|band| band.role == role)
                .unwrap_or(fallback.min(max_index))
        };
        Self {
            kind: BandMode::Original,
            rgb: [
                channel(BandRole::Red, 0),
                channel(BandRole::Green, 1),
                channel(BandRole::Blue, 2),
            ],
            single: info
                .bands
                .iter()
                .position(|band| matches!(band.role, BandRole::Gray | BandRole::Palette))
                .unwrap_or(0),
        }
    }

    fn mode(&self) -> DisplayMode {
        match self.kind {
            BandMode::Original => DisplayMode::Original,
            BandMode::Composite => {
                let [red, green, blue] = self.rgb;
                DisplayMode::Composite { red, green, blue }
            }
            BandMode::Single => DisplayMode::Single(self.single),
        }
    }

    fn show(&mut self, ui: &mut Ui, language: Language, info: &RasterInfo) {
        ui.horizontal(|ui| {
            let label = control_label(ui, language, "模式");
            let width = ui.available_width();
            picker(
                ui,
                language,
                "band display mode",
                width,
                language.text(self.kind.label()),
                |ui| {
                    for mode in [BandMode::Original, BandMode::Composite, BandMode::Single] {
                        if ui
                            .selectable_value(&mut self.kind, mode, language.text(mode.label()))
                            .clicked()
                        {
                            ui.close();
                        }
                    }
                },
            )
            .labelled_by(label.id);
        });
        match self.kind {
            BandMode::Original => {}
            BandMode::Composite => {
                let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
                let column = (row.x - 2.0 * ui.spacing().item_spacing.x) / 3.0;
                let layout = horizontal_layout(language.rtl(), Align::Center);
                ui.allocate_ui_with_layout(row, layout, |ui| {
                    for ((letter, color), selected) in [("R", "红色"), ("G", "绿色"), ("B", "蓝色")]
                        .into_iter()
                        .zip(&mut self.rgb)
                    {
                        ui.allocate_ui_with_layout(vec2(column, row.y), layout, |ui| {
                            let spacing = ui.spacing_mut();
                            spacing.item_spacing.x = 5.0;
                            spacing.button_padding.x = 7.0;
                            spacing.icon_spacing = 4.0;
                            let caption = ui.label(RichText::new(letter).strong().weak());
                            let name = language.tr(color);
                            caption.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::WidgetType::Label, true, name)
                            });
                            let caption = hover_text(caption, language, name);
                            band_picker(ui, language, color, caption, selected, info);
                        });
                    }
                });
            }
            BandMode::Single => {
                ui.horizontal(|ui| {
                    let caption = control_label(ui, language, "波段");
                    band_picker(ui, language, "波段", caption, &mut self.single, info);
                });
            }
        }
    }
}

fn band_picker(
    ui: &mut Ui,
    language: Language,
    id: &str,
    caption: Response,
    selected: &mut usize,
    info: &RasterInfo,
) {
    let selected_name = band_name(language, info, *selected);
    let width = ui.available_width();
    let combo = picker(
        ui,
        language,
        id,
        width,
        crate::bidi::display(&selected_name, language.rtl()),
        |ui| {
            let menu_width = width.clamp(215.0, 360.0);
            ui.set_width(menu_width);
            let text_width = menu_width - 2.0 * ui.spacing().button_padding.x;
            for index in 0..info.bands.len() {
                let name = band_name(language, info, index);
                let text = wrapped_text_to_width(ui, &name, language.rtl(), text_width);
                if ui
                    .add(Button::selectable(*selected == index, text).wrap())
                    .clicked()
                {
                    *selected = index;
                    ui.close();
                }
            }
        },
    )
    .labelled_by(caption.id);
    hover_text(combo, language, selected_name);
}

fn control_label(ui: &mut Ui, language: Language, msgid: &str) -> Response {
    let width = (ui.available_width() * 0.33).clamp(65.0, 94.0);
    ui.allocate_ui_with_layout(
        vec2(width, 26.0),
        horizontal_layout(language.rtl(), Align::Center),
        |ui| {
            ui.set_min_width(width);
            let text = wrapped_text(ui, language.tr(msgid), language.rtl());
            ui.add(Label::new(RichText::new(text).weak()).wrap())
        },
    )
    .inner
}

fn language_picker(ui: &mut Ui, selected: &mut Language) {
    let language = *selected;
    let displayed_name =
        |choice: Language| crate::bidi::display(choice.native_name(), choice.rtl());
    let combo = picker(
        ui,
        language,
        "language",
        114.0,
        displayed_name(language),
        |ui| {
            for choice in Language::ALL {
                ui.selectable_value(selected, choice, displayed_name(choice));
            }
        },
    );
    let caption = ui.label(language.text("语言"));
    combo.labelled_by(caption.id);
}

fn theme_picker(ui: &mut Ui, language: Language, theme: &mut Theme, palette: &Palette) {
    let button_size = vec2(28.0, 26.0);
    let (_, track) = ui.allocate_space(vec2(2.0 * button_size.x + 6.0, button_size.y + 4.0));
    ui.painter().rect_filled(track, 9, palette.control);
    let inset = track.shrink(2.0);
    let current = *theme;
    for (choice, label) in [(Theme::Light, "浅色"), (Theme::Dark, "深色")] {
        let left = (choice == Theme::Light) != language.rtl();
        let x = if left {
            inset.left()
        } else {
            inset.right() - button_size.x
        };
        let rect = Rect::from_min_size(pos2(x, inset.top()), button_size);
        let response = ui
            .interact(
                rect,
                ui.make_persistent_id(("theme", choice)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let selected = current == choice;
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::RadioButton,
                ui.is_enabled(),
                selected,
                language.tr(label),
            )
        });

        let (fill, border) = match (selected, current) {
            (true, Theme::Light) => (palette.panel, Stroke::new(1.0, palette.border)),
            (true, Theme::Dark) => (palette.border, Stroke::new(1.0, palette.hover_border)),
            (false, _) if response.hovered() => (palette.hover, Stroke::NONE),
            (false, _) => (Color32::TRANSPARENT, Stroke::NONE),
        };
        let border = if response.has_focus() {
            Stroke::new(1.0, palette.accent)
        } else {
            border
        };
        ui.painter()
            .rect(rect, 7, fill, border, egui::StrokeKind::Inside);
        let icon_color = if selected || response.hovered() {
            palette.text
        } else {
            palette.muted
        };
        paint_theme_icon(ui, rect, choice, Stroke::new(1.5, icon_color));

        let mut tooltip = egui::Tooltip::for_enabled(&response);
        tooltip.popup = tooltip.popup.frame(
            Frame::new()
                .fill(Palette::DARK.canvas)
                .corner_radius(6)
                .inner_margin(Margin::symmetric(9, 5)),
        );
        tooltip.show(|ui| {
            ui.label(RichText::new(language.text(label)).color(Palette::DARK.text));
        });
        if response.clicked() {
            *theme = choice;
        }
    }
}

fn paint_theme_icon(ui: &Ui, rect: Rect, theme: Theme, stroke: Stroke) {
    let painter = ui.painter();
    let center = rect.center();
    match theme {
        Theme::Light => {
            painter.circle_stroke(center, 4.0, stroke);
            for ray in 0..8 {
                let direction = Vec2::angled(ray as f32 * std::f32::consts::FRAC_PI_4);
                painter.line_segment([center + direction * 6.6, center + direction * 8.6], stroke);
            }
        }
        Theme::Dark => {
            let right = vec2(8.25, 0.75);
            let bottom = vec2(0.0, 8.28);
            let left = vec2(-8.28, 0.0);
            let top = vec2(-0.75, -8.25);
            let inner_top = vec2(-0.32, -7.5);
            let inner_right = vec2(7.5, 0.32);

            // Join the outer and inner arcs with short, rounded curves at both tips.
            let mut outline = Vec::new();
            for curve in [
                [right, vec2(7.85, 5.0), vec2(4.3, 8.28), bottom],
                [bottom, vec2(-4.57, 8.28), vec2(-8.28, 4.57), left],
                [left, vec2(-8.28, -4.3), vec2(-5.0, -7.85), top],
                [top, vec2(0.2, -8.34), vec2(0.35, -8.14), inner_top],
                [inner_top, vec2(-7.1, -1.1), vec2(1.1, 7.1), inner_right],
                [inner_right, vec2(8.14, -0.35), vec2(8.34, -0.2), right],
            ] {
                let curve = egui::epaint::CubicBezierShape::from_points_stroke(
                    curve.map(|point| center + point),
                    false,
                    Color32::TRANSPARENT,
                    Stroke::NONE,
                );
                outline.extend(curve.flatten(Some(0.1)).into_iter().skip(1));
            }
            painter.add(egui::Shape::closed_line(outline, stroke));
        }
    }
}

fn picker(
    ui: &mut Ui,
    language: Language,
    id_salt: &str,
    width: f32,
    selected_text: String,
    items: impl FnOnce(&mut Ui),
) -> Response {
    if !language.rtl() {
        return ComboBox::from_id_salt(id_salt)
            .width(width)
            .truncate()
            .selected_text(selected_text)
            .show_ui(ui, items)
            .response;
    }

    // egui's combo box paints its selection on the left and its indicator on the right.
    let indicator = ui.make_persistent_id((id_salt, "indicator"));
    let button = ui.push_id(id_salt, |ui| {
        Button::new(egui::Atom::custom(indicator, vec2(9.0, 9.0)))
            .right_text(selected_text.clone())
            .min_size(vec2(width, 0.0))
            .truncate()
            .atom_ui(ui)
    });
    let response = button.inner.response.clone();
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::new(egui::WidgetType::ComboBox);
        info.enabled = ui.is_enabled();
        info.current_text_value = Some(selected_text.clone());
        info
    });
    for (_, rect) in button.inner.custom_rects() {
        paint_chevron(ui, rect, egui::Direction::TopDown, &response);
    }
    Popup::menu(&response)
        .align(egui::RectAlign::BOTTOM_END)
        .layout(Layout::top_down_justified(Align::Max))
        .width(response.rect.width())
        .show(|ui| {
            let max_height = ui.spacing().combo_height;
            ScrollArea::vertical()
                .max_height(max_height)
                .show(ui, items);
        });
    response
}

fn show_metadata(ui: &mut Ui, language: Language, info: &RasterInfo) {
    for section in metadata::sections(info) {
        let id = ui.make_persistent_id(section.id());
        let title = section.title(language);
        let copy = || section.text(language);
        if let Some(expanded) = section.expanded() {
            ui.separator();
            metadata_group(ui, language, id, &title, expanded, copy, |ui| {
                show_metadata_fields(ui, language, id, section, expanded);
            });
        } else {
            metadata_header(ui, language, id, &title, copy, |ui| {
                section_heading(ui, language.text("数据集"));
            });
            show_metadata_fields(ui, language, id, section, false);
            ui.add_space(6.0);
        }
    }
}

fn show_metadata_fields(
    ui: &mut Ui,
    language: Language,
    id: egui::Id,
    section: metadata::Section<'_>,
    primary: bool,
) {
    for (index, field) in section.fields(language).into_iter().enumerate() {
        let Some(label) = &field.label else {
            let display = wrapped_text(ui, &field.value, field.rtl);
            ui.add(Label::new(RichText::new(display).weak()).wrap());
            continue;
        };
        if primary && label == "WKT" {
            metadata_group(
                ui,
                language,
                id.with(("WKT", index)),
                label,
                false,
                || format!("[{label}]\n{}\n", field.value),
                |ui| {
                    let display = wrapped_text(ui, &field.value, field.rtl);
                    selectable_metadata_value(ui, language, display, field.raw());
                },
            );
        } else {
            let value = metadata_field(ui, language, label, field.raw(), |ui| {
                wrapped_text(ui, &field.value, field.rtl)
            });
            if let Some(hint) = field.hint {
                hover_text(value, language, hint);
            }
        }
    }
}

fn metadata_field(
    ui: &mut Ui,
    language: Language,
    key: &str,
    raw: &str,
    display: impl FnOnce(&Ui) -> String,
) -> Response {
    let key_width = (ui.available_width() * 0.36).clamp(75.0, 150.0);
    ui.horizontal_top(|ui| {
        ui.scope_builder(
            UiBuilder::new().layout(Layout::top_down(leading_alignment(language))),
            |ui| {
                ui.set_width(key_width);
                let key = wrapped_text(ui, key, language.rtl());
                ui.add(Label::new(RichText::new(key).weak()).wrap());
            },
        );
        let display = display(ui);
        selectable_metadata_value(ui, language, display, raw)
    })
    .inner
}

fn selectable_metadata_value(
    ui: &mut Ui,
    language: Language,
    display: String,
    raw: &str,
) -> Response {
    let unchanged = display == raw;
    let label = Label::new(display)
        .selectable(unchanged)
        .wrap()
        .halign(Align::Min);
    if unchanged {
        return ui.add(label);
    }
    let response = ui.add(label.sense(Sense::click()));
    Popup::context_menu(&response)
        .layout(Layout::top_down_justified(leading_alignment(language)))
        .show(|ui| {
            if ui.button(language.text("复制值")).clicked() {
                ui.ctx().copy_text(raw.to_owned());
                ui.close();
            }
        });
    response
}

fn metadata_header<R>(
    ui: &mut Ui,
    language: Language,
    id: egui::Id,
    title: &str,
    copy: impl FnOnce() -> String,
    add_title: impl FnOnce(&mut Ui) -> R,
) -> R {
    let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(
        row,
        horizontal_layout(!language.rtl(), Align::Center),
        |ui| {
            ui.push_id(id.with("copy"), |ui| {
                copy_section(ui, language, title, copy)
            });
            ui.with_layout(horizontal_layout(language.rtl(), Align::Center), add_title)
                .inner
        },
    )
    .inner
}

fn copy_section(ui: &mut Ui, language: Language, title: &str, copy: impl FnOnce() -> String) {
    let (rect, response) = ui.allocate_exact_size(vec2(25.0, 25.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let name = language.format_logical("复制章节 {0}", &[title]);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
    let now = ui.input(|input| input.time);
    if response.clicked() {
        ui.ctx().copy_text(copy());
        ui.data_mut(|data| data.insert_temp(response.id, now + 1.2));
        ui.ctx().request_repaint_after(Duration::from_millis(1200));
    }
    let copied = ui
        .data(|data| data.get_temp::<f64>(response.id))
        .is_some_and(|until| until > now);

    let palette = Palette::for_theme(ui.ctx().theme());
    let highlighted = response.hovered() || response.has_focus();
    let (fill, ink) = if highlighted {
        (palette.hover, palette.text)
    } else {
        (palette.panel, palette.muted.gamma_multiply(0.68))
    };
    let painter = ui.painter();
    if highlighted {
        let focus = if response.has_focus() {
            Stroke::new(1.0, palette.accent)
        } else {
            Stroke::NONE
        };
        painter.rect(rect, 4, fill, focus, egui::StrokeKind::Inside);
    }
    let center = rect.center();
    if copied {
        painter.add(egui::Shape::line(
            vec![
                center + vec2(-5.0, 0.0),
                center + vec2(-1.5, 3.5),
                center + vec2(5.0, -3.5),
            ],
            Stroke::new(1.4, palette.accent),
        ));
    } else {
        let rear = Rect::from_center_size(center + vec2(-1.8, -1.8), vec2(9.0, 10.0));
        let front = rear.translate(vec2(3.4, 3.4));
        let stroke = Stroke::new(1.2, ink);
        painter.rect_stroke(rear, 1, stroke, egui::StrokeKind::Inside);
        painter.rect(front, 1, fill, stroke, egui::StrokeKind::Inside);
    }
    hover_text(
        response,
        language,
        if copied {
            language.tr("已复制")
        } else {
            &name
        },
    );
}

fn metadata_group(
    ui: &mut Ui,
    language: Language,
    id: egui::Id,
    title: &str,
    expanded: bool,
    copy: impl FnOnce() -> String,
    add_body: impl FnOnce(&mut Ui),
) {
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, expanded);
    let rtl = language.rtl();
    metadata_header(ui, language, id, title, copy, |ui| {
        let indicator = egui::Atom::custom(id.with("indicator"), vec2(9.0, 9.0));
        let text_width = ui.available_width()
            - 2.0 * ui.spacing().button_padding.x
            - 9.0
            - ui.spacing().icon_spacing;
        let title = wrapped_text_to_width(ui, title, rtl, text_width);
        let button = if rtl {
            Button::new((title, indicator))
        } else {
            Button::new((indicator, title))
        }
        .wrap()
        .frame_when_inactive(false)
        .atom_ui(ui);
        if button.response.clicked() {
            state.toggle(ui);
        }
        let direction = if state.is_open() {
            egui::Direction::TopDown
        } else if rtl {
            egui::Direction::RightToLeft
        } else {
            egui::Direction::LeftToRight
        };
        for (_, rect) in button.custom_rects() {
            paint_chevron(ui, rect, direction, &button.response);
        }
    });
    state.show_body_unindented(ui, |ui| {
        let indent = ui.spacing().indent as i8;
        let margin = if rtl {
            Margin {
                right: indent,
                ..Margin::ZERO
            }
        } else {
            Margin {
                left: indent,
                ..Margin::ZERO
            }
        };
        Frame::new().inner_margin(margin).show(ui, add_body);
    });
}

fn paint_chevron(ui: &Ui, rect: Rect, direction: egui::Direction, response: &Response) {
    let points = match direction {
        egui::Direction::LeftToRight => [vec2(-1.5, -3.0), vec2(1.5, 0.0), vec2(-1.5, 3.0)],
        egui::Direction::RightToLeft => [vec2(1.5, -3.0), vec2(-1.5, 0.0), vec2(1.5, 3.0)],
        _ => [vec2(-3.0, -1.5), vec2(0.0, 1.5), vec2(3.0, -1.5)],
    };
    ui.painter().add(egui::Shape::line(
        points
            .into_iter()
            .map(|point| rect.center() + point)
            .collect(),
        ui.style().interact(response).fg_stroke,
    ));
}

fn section_heading(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).strong().size(14.0));
}

fn configure_style(ctx: &egui::Context, theme: Theme) {
    let palette = Palette::for_theme(theme);
    let mut style = (*ctx.style_of(theme)).clone();
    for (text_style, size) in [
        (egui::TextStyle::Heading, 19.0),
        (egui::TextStyle::Body, 14.0),
        (egui::TextStyle::Button, 14.0),
        (egui::TextStyle::Small, 12.0),
    ] {
        style
            .text_styles
            .insert(text_style, FontId::proportional(size));
    }
    style.spacing.item_spacing = vec2(8.0, 7.0);
    style.spacing.interact_size = vec2(52.0, 30.0);
    style.spacing.button_padding = vec2(10.0, 4.0);

    let mut visuals = match theme {
        Theme::Dark => egui::Visuals::dark(),
        Theme::Light => egui::Visuals::light(),
    };
    visuals.weak_text_color = Some(palette.muted);
    visuals.panel_fill = palette.panel;
    visuals.window_fill = palette.panel;
    visuals.window_stroke = Stroke::new(1.0, palette.border);
    visuals.extreme_bg_color = palette.canvas;
    visuals.faint_bg_color = palette.chrome;
    visuals.code_bg_color = palette.control;
    visuals.error_fg_color = palette.error;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.border);
    for (widget, fill, stroke) in [
        (
            &mut visuals.widgets.inactive,
            palette.control,
            Stroke::new(1.0, palette.border),
        ),
        (
            &mut visuals.widgets.hovered,
            palette.hover,
            Stroke::new(1.0, palette.hover_border),
        ),
        (
            &mut visuals.widgets.active,
            palette.hover,
            Stroke::new(1.5, palette.text),
        ),
        (
            &mut visuals.widgets.open,
            palette.hover,
            Stroke::new(1.0, palette.accent),
        ),
    ] {
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.bg_stroke = stroke;
        widget.fg_stroke.color = palette.text;
    }
    visuals.selection.bg_fill = palette.selection;
    visuals.selection.stroke = Stroke::new(1.0, palette.accent);
    style.visuals = visuals;
    ctx.set_style_of(theme, style);
}

fn apply_theme(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(theme);
    let native_theme = match theme {
        Theme::Dark => egui::viewport::SystemTheme::Dark,
        Theme::Light => egui::viewport::SystemTheme::Light,
    };
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(native_theme));
}

fn primary_button(text: String, palette: &Palette) -> Button<'static> {
    Button::new(RichText::new(text).strong().color(palette.accent_ink)).fill(palette.accent)
}

fn message_title(ui: &mut Ui, title: String) {
    ui.label(RichText::new(title).strong().size(23.0));
}

fn message_text(ui: &mut Ui, text: &str, rtl: bool) {
    let text = wrapped_text(ui, text, rtl);
    ui.add(
        Label::new(RichText::new(text).weak())
            .wrap()
            .halign(Align::Center),
    );
}

fn leading_alignment(language: Language) -> Align {
    if language.rtl() {
        Align::Max
    } else {
        Align::Min
    }
}

fn horizontal_layout(rtl: bool, vertical_alignment: Align) -> Layout {
    if rtl {
        Layout::right_to_left(vertical_alignment)
    } else {
        Layout::left_to_right(vertical_alignment)
    }
}

fn hover_text(response: Response, language: Language, text: impl AsRef<str>) -> Response {
    let add_contents = |ui: &mut Ui| {
        let alignment = leading_alignment(language);
        ui.with_layout(Layout::top_down(alignment), |ui| {
            let display = wrapped_text(ui, text.as_ref(), language.rtl());
            ui.add(Label::new(display).wrap());
        });
    };
    if response.enabled() {
        response.on_hover_ui(add_contents)
    } else {
        response.on_disabled_hover_ui(add_contents)
    }
}

fn wrapped_text(ui: &Ui, logical: &str, rtl: bool) -> String {
    wrapped_text_to_width(ui, logical, rtl, ui.available_width())
}

fn wrapped_text_to_width(ui: &Ui, logical: &str, rtl: bool, width: f32) -> String {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.fonts_mut(|fonts| {
        crate::bidi::wrap_display(logical, rtl, width, |line| {
            fonts
                .layout_no_wrap(line.to_owned(), font.clone(), Color32::WHITE)
                .size()
                .x
        })
    })
}

const METADATA_ONLY_REASON: &str = "文件超过 1 GiB，且未包含金字塔，因此只读取元数据。";

fn duration_text(duration: Duration) -> String {
    if duration.as_secs() >= 1 {
        format!("{:.3} s", duration.as_secs_f64())
    } else {
        format!("{:.1} ms", duration.as_secs_f64() * 1000.0)
    }
}

enum Benchmark {
    Idle,
    Running,
    Finished(BenchmarkSample),
    Failed(String),
}

struct BenchmarkSample {
    elapsed: Duration,
    window: RasterWindow,
    output: [u32; 2],
}

fn benchmark_output(canvas: Vec2) -> [u32; 2] {
    let (width, height) = (canvas.x.max(1.0), canvas.y.max(1.0));
    let scale = 1.0_f32
        .min(4096.0 / width.max(height))
        .min((2_097_152.0 / (width * height)).sqrt());
    [
        (width * scale).floor().max(1.0) as u32,
        (height * scale).floor().max(1.0) as u32,
    ]
}

struct DocumentJob {
    document: u64,
    path: Option<PathBuf>,
}

struct PreviewJob {
    document: u64,
    revision: u64,
    request: ReadRequest,
    mode: DisplayMode,
}

struct BenchmarkJob {
    document: u64,
    path: PathBuf,
    window: RasterWindow,
    output: [u32; 2],
    mode: DisplayMode,
}

enum Job {
    Document(DocumentJob),
    Preview(PreviewJob),
    Benchmark(BenchmarkJob),
}

struct Completed<T> {
    document: u64,
    outcome: std::result::Result<T, String>,
}

struct PreviewResult {
    document: u64,
    revision: u64,
    window: RasterWindow,
    image: std::result::Result<ColorImage, String>,
}

#[derive(Default)]
struct WorkerResults {
    document: Option<Completed<RasterInfo>>,
    preview: Option<PreviewResult>,
    benchmark: Option<Completed<BenchmarkSample>>,
}

#[derive(Default)]
struct Mailbox {
    shutdown: bool,
    document_id: u64,
    preview_revision: u64,
    document: Option<DocumentJob>,
    // Coalesce viewport changes while the raster worker is busy.
    preview: Option<PreviewJob>,
    benchmark: Option<BenchmarkJob>,
    results: WorkerResults,
}

impl Mailbox {
    fn next_job(&mut self) -> Option<Job> {
        self.document
            .take()
            .map(Job::Document)
            .or_else(|| self.benchmark.take().map(Job::Benchmark))
            .or_else(|| self.preview.take().map(Job::Preview))
    }
}

type WorkerQueue = Arc<(Mutex<Mailbox>, Condvar)>;

struct Worker {
    queue: WorkerQueue,
}

impl Worker {
    fn spawn(ctx: egui::Context) -> std::result::Result<Self, String> {
        let queue = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        let thread_queue = Arc::clone(&queue);
        thread::Builder::new()
            .name(String::from("raster-io"))
            .spawn(move || worker_loop(thread_queue, ctx))
            .map_err(|error| format!("无法启动栅格读取线程\n{error}"))?;
        Ok(Self { queue })
    }

    fn change_document(&self, document: u64, path: Option<PathBuf>) {
        let mut mailbox = self.queue.0.lock().expect("worker mailbox");
        mailbox.document_id = document;
        mailbox.document = Some(DocumentJob { document, path });
        mailbox.preview = None;
        mailbox.benchmark = None;
        mailbox.results = WorkerResults::default();
        self.queue.1.notify_one();
    }

    fn set_preview(&self, revision: u64, preview: Option<PreviewJob>) {
        let mut mailbox = self.queue.0.lock().expect("worker mailbox");
        mailbox.preview_revision = revision;
        mailbox.preview = preview;
        mailbox.results.preview = None;
        self.queue.1.notify_one();
    }

    fn set_benchmark(&self, job: BenchmarkJob) {
        self.queue.0.lock().expect("worker mailbox").benchmark = Some(job);
        self.queue.1.notify_one();
    }

    fn take_results(&self) -> WorkerResults {
        mem::take(&mut self.queue.0.lock().expect("worker mailbox").results)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.queue.0.lock().expect("worker mailbox").shutdown = true;
        self.queue.1.notify_one();
    }
}

fn worker_loop(queue: WorkerQueue, ctx: egui::Context) {
    let mut raster: Option<OpenRaster> = None;
    loop {
        let job = {
            let mut mailbox = queue.0.lock().expect("worker mailbox");
            loop {
                if mailbox.shutdown {
                    return;
                }
                if let Some(job) = mailbox.next_job() {
                    break job;
                }
                mailbox = queue.1.wait(mailbox).expect("worker mailbox");
            }
        };
        match job {
            Job::Document(job) => {
                raster = None;
                let Some(path) = job.path else { continue };
                let opened = RasterReader::open(&path);
                let outcome = opened
                    .as_ref()
                    .map(|reader| reader.info().clone())
                    .map_err(|error| format!("{}\n{error:#}", path.display()));
                let mut mailbox = queue.0.lock().expect("worker mailbox");
                if mailbox.document_id != job.document || mailbox.shutdown {
                    continue;
                }
                raster = opened.ok().map(|reader| OpenRaster {
                    reader,
                    mappings: Vec::new(),
                });
                mailbox.results.document = Some(Completed {
                    document: job.document,
                    outcome,
                });
            }
            Job::Preview(job) => {
                let Some(raster) = &mut raster else { continue };
                let image = raster
                    .preview(&job.request, job.mode)
                    .map_err(|error| format!("{error:#}"));
                let mut mailbox = queue.0.lock().expect("worker mailbox");
                if mailbox.document_id != job.document
                    || mailbox.preview_revision != job.revision
                    || mailbox.shutdown
                {
                    continue;
                }
                mailbox.results.preview = Some(PreviewResult {
                    document: job.document,
                    revision: job.revision,
                    window: job.request.window,
                    image,
                });
            }
            Job::Benchmark(job) => {
                let outcome = run_benchmark(&job).map_err(|error| format!("{error:#}"));
                let mut mailbox = queue.0.lock().expect("worker mailbox");
                if mailbox.document_id != job.document || mailbox.shutdown {
                    continue;
                }
                mailbox.results.benchmark = Some(Completed {
                    document: job.document,
                    outcome,
                });
            }
        }
        ctx.request_repaint();
    }
}

struct OpenRaster {
    reader: RasterReader,
    mappings: Vec<(DisplayMode, ColorMapping)>,
}

impl OpenRaster {
    fn preview(&mut self, request: &ReadRequest, mode: DisplayMode) -> Result<ColorImage> {
        if let Some(index) = self.mappings.iter().position(|(cached, _)| *cached == mode) {
            let entry = self.mappings.remove(index);
            self.mappings.push(entry);
            let mapping = &self.mappings.last().expect("active mapping").1;
            let pixels = self.reader.read(request).context("读取当前可见范围失败")?;
            return preview_image(mapping, &pixels);
        }

        let info = self.reader.info();
        let mut mapping = ColorMapping::for_mode(info, mode);
        let entire = RasterWindow {
            x: 0,
            y: 0,
            width: info.width,
            height: info.height,
        };
        if mapping.uses_stretch() && request.window != entire {
            let mut overview = Viewport::new(info.width, info.height);
            overview.fit([512.0, 512.0]);
            if let Some(sample) = overview.request(mapping.bands().to_vec()) {
                let pixels = self
                    .reader
                    .read(&sample)
                    .context("读取显示范围的统计样本失败")?;
                mapping.prepare(&pixels).context("计算波段显示范围失败")?;
            }
        }
        let pixels = self.reader.read(request).context("读取当前可见范围失败")?;
        if mapping.uses_stretch() && request.window == entire {
            mapping.prepare(&pixels).context("计算波段显示范围失败")?;
        }
        let image = preview_image(&mapping, &pixels)?;
        if self.mappings.len() == 4 {
            self.mappings.remove(0);
        }
        self.mappings.push((mode, mapping));
        Ok(image)
    }
}

fn preview_image(mapping: &ColorMapping, pixels: &RasterPixels) -> Result<ColorImage> {
    let rgba = mapping.render(pixels).context("生成栅格颜色失败")?;
    Ok(ColorImage::from_rgba_unmultiplied(
        [pixels.width as usize, pixels.height as usize],
        &rgba,
    ))
}

fn run_benchmark(job: &BenchmarkJob) -> Result<BenchmarkSample> {
    let start = Instant::now();
    let mut reader = RasterReader::open(&job.path).context("测速时重新打开文件失败")?;
    let mut mapping = ColorMapping::for_mode(reader.info(), job.mode);
    let request = ReadRequest {
        window: job.window,
        width: job.output[0],
        height: job.output[1],
        bands: mapping.bands().to_vec(),
    };
    let pixels = reader.read(&request).context("测速时读取左上角区域失败")?;
    if mapping.uses_stretch() {
        mapping
            .prepare(&pixels)
            .context("测速时计算波段显示范围失败")?;
    }
    let _ = preview_image(&mapping, &pixels)?;
    Ok(BenchmarkSample {
        elapsed: start.elapsed(),
        window: job.window,
        output: job.output,
    })
}
