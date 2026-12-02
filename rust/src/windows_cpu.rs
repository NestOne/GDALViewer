use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context as _, Result, anyhow};
use egui::ViewportId;
use egui::viewport::SystemTheme;
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use egui_winit::accesskit_winit;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Icon, Theme, Window, WindowId};

use crate::preferences::Preferences;
use crate::ui::ViewerApp;
use crate::{APP_ICON, APP_TITLE, INITIAL_SIZE, MINIMUM_SIZE, install_fonts};

pub fn run(initial_path: Option<PathBuf>, preferences: Preferences) -> Result<()> {
    let event_loop = EventLoop::with_user_event()
        .build()
        .context("create window event loop")?;
    let mut viewer = WindowsViewer {
        initial_path,
        preferences,
        events: event_loop.create_proxy(),
        window: None,
        repaint_at: None,
        error: None,
    };
    event_loop.run_app(&mut viewer)?;
    viewer.error.map_or(Ok(()), Err)
}

enum UserEvent {
    Repaint { when: Instant, pass: u64 },
    Accessibility(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for UserEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Accessibility(event)
    }
}

struct WindowsViewer {
    initial_path: Option<PathBuf>,
    preferences: Preferences,
    events: EventLoopProxy<UserEvent>,
    window: Option<CpuWindow>,
    repaint_at: Option<Instant>,
    error: Option<anyhow::Error>,
}

impl ApplicationHandler<UserEvent> for WindowsViewer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        match CpuWindow::new(
            event_loop,
            self.events.clone(),
            self.initial_path.take(),
            self.preferences,
        ) {
            Ok(window) => {
                window.window.set_visible(true);
                window.window.request_redraw();
                self.window = Some(window);
            }
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(window) = self.window.as_mut().filter(|w| w.window.id() == id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                self.repaint_at = None;
                if let Err(error) = window.redraw() {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
            _ => {
                if window.input.on_window_event(&window.window, &event).repaint {
                    window.window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        let Some(window) = &mut self.window else {
            return;
        };
        match event {
            UserEvent::Repaint { when, pass } => {
                let current = window.ctx.cumulative_pass_nr();
                if current == pass || current == pass.saturating_add(1) {
                    self.repaint_at = Some(self.repaint_at.map_or(when, |old| old.min(when)));
                }
            }
            UserEvent::Accessibility(event) if event.window_id == window.window.id() => {
                use accesskit_winit::WindowEvent;
                match event.window_event {
                    WindowEvent::InitialTreeRequested => window.ctx.enable_accesskit(),
                    WindowEvent::ActionRequested(request) => {
                        window.input.on_accesskit_action_request(request);
                    }
                    WindowEvent::AccessibilityDeactivated => {
                        window.ctx.disable_accesskit();
                        return;
                    }
                }
                window.window.request_redraw();
            }
            UserEvent::Accessibility(_) => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.repaint_at.is_some_and(|when| when <= Instant::now()) {
            self.repaint_at = None;
            if let Some(window) = &self.window {
                window.window.request_redraw();
            }
        }
        event_loop.set_control_flow(
            self.repaint_at
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
        );
    }
}

struct CpuWindow {
    ctx: egui::Context,
    app: ViewerApp,
    input: egui_winit::State,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    renderer: EguiSoftwareRender,
    window: Arc<Window>,
}

impl CpuWindow {
    fn new(
        event_loop: &ActiveEventLoop,
        events: EventLoopProxy<UserEvent>,
        initial_path: Option<PathBuf>,
        preferences: Preferences,
    ) -> Result<Self> {
        let rgba =
            image::load_from_memory_with_format(APP_ICON, image::ImageFormat::Png)?.into_rgba8();
        let (width, height) = rgba.dimensions();
        let icon = Icon::from_rgba(rgba.into_raw(), width, height)?;
        let attributes = Window::default_attributes()
            .with_title(APP_TITLE)
            .with_inner_size(LogicalSize::<f32>::from(INITIAL_SIZE))
            .with_min_inner_size(LogicalSize::<f32>::from(MINIMUM_SIZE))
            .with_window_icon(Some(icon))
            .with_visible(false);
        let window = Arc::new(event_loop.create_window(attributes)?);
        let context = softbuffer::Context::new(window.clone())
            .map_err(|err| anyhow!("initialize window buffer: {err}"))?;
        let surface = softbuffer::Surface::new(&context, window.clone())
            .map_err(|err| anyhow!("create window buffer: {err}"))?;

        let ctx = egui::Context::default();
        let mut input = egui_winit::State::new(
            ctx.clone(),
            ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        input.init_accesskit(event_loop, &window, events.clone());
        ctx.set_request_repaint_callback(move |request| {
            if let Some(when) = Instant::now().checked_add(request.delay) {
                let _ = events.send_event(UserEvent::Repaint {
                    when,
                    pass: request.current_cumulative_pass_nr,
                });
            }
        });
        install_fonts(&ctx, preferences.language);
        let app = ViewerApp::new(&ctx, initial_path, preferences);

        Ok(Self {
            ctx,
            app,
            input,
            surface,
            renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra),
            window,
        })
    }

    fn redraw(&mut self) -> Result<()> {
        let size = self.window.inner_size();
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return Ok(());
        };

        let viewport = self
            .input
            .egui_input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default();
        egui_winit::update_viewport_info(viewport, &self.ctx, &self.window, false);
        let raw_input = self.input.take_egui_input(&self.window);
        let mut output = self
            .ctx
            .run(raw_input, |ctx| self.app.update(ctx, self.window.as_ref()));
        self.input
            .handle_platform_output(&self.window, output.platform_output);
        if let Some(viewport) = output.viewport_output.remove(&ViewportId::ROOT) {
            for command in viewport.commands {
                if let egui::ViewportCommand::SetTheme(theme) = command {
                    self.window.set_theme(match theme {
                        SystemTheme::Dark => Some(Theme::Dark),
                        SystemTheme::Light => Some(Theme::Light),
                        SystemTheme::SystemDefault => None,
                    });
                }
            }
        }

        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        self.surface
            .resize(width, height)
            .map_err(|err| anyhow!("resize window buffer: {err}"))?;
        let mut buffer = self
            .surface
            .buffer_mut()
            .map_err(|err| anyhow!("map window buffer: {err}"))?;
        buffer.fill(0);
        self.renderer.render(
            &mut BufferMutRef::new(
                bytemuck::cast_slice_mut(&mut buffer),
                size.width as usize,
                size.height as usize,
            ),
            &primitives,
            &output.textures_delta,
            output.pixels_per_point,
        );
        self.window.pre_present_notify();
        buffer
            .present()
            .map_err(|err| anyhow!("present window buffer: {err}"))?;
        Ok(())
    }
}
