//! A tile map drawn by application GPU code inside GPUI's own renderer, through
//! `Window::paint_custom`: with Direct3D 11 on Windows
//! (`gpui_d3d11::D3D11CustomPainter`), with Metal on macOS
//! (`gpui_apple::MetalCustomPainter`) and with wgpu on Linux
//! (`gpui_wgpu::WgpuCustomPainter`).
//!
//! The map is one quad. The fragment shader turns a pixel into a map cell, reads
//! the cell's terrain and samples that terrain's layer of a texture array, so
//! panning and zooming are a uniform write. Ordinary GPUI elements are painted
//! over it to show that the drawing order holds.
//!
//! ```sh
//! cargo run -p custom_paint_map -- <map.am1> <tiles.bmp>
//! ```
//!
//! where `map.am1` is a Kharnographer map and `tiles.bmp` a QuestOR tile strip
//! (1024×80, its top 32 pixels holding one 32×32 tile per terrain).

mod map;

#[cfg(target_os = "windows")]
#[path = "d3d11_painter.rs"]
mod painter;
#[cfg(target_os = "macos")]
#[path = "metal_painter.rs"]
mod painter;
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
#[path = "wgpu_painter.rs"]
mod painter;

use std::any::Any;
use std::sync::{Arc, Mutex};

use gpui::{
    App, Bounds, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent,
    Pixels, Point, ScrollEvent, SharedString, Window, WindowBounds, WindowOptions, canvas, div,
    point, prelude::*, px, rgb, rgba, size,
};
use gpui_platform::application;

use map::{Am1, MIP_LEVELS, TERRAIN_NAMES, TILE, ViewUniform, read_am1, read_tiles};
use painter::BACKEND;

struct MapView {
    map: Arc<Am1>,
    /// Written while painting, read by the painter when the frame is drawn.
    view: Arc<Mutex<ViewUniform>>,
    /// The renderer's wrapper around the painter, for `Window::paint_custom`.
    paint: Arc<dyn Any + Send + Sync>,
    /// Map cell coordinates at the map element's top-left corner.
    origin: Point<f32>,
    /// Logical pixels per cell.
    cell_px: f32,
    drag_from: Option<(Point<Pixels>, Point<f32>)>,
    hover: Option<(u32, u32)>,
    map_bounds: Bounds<Pixels>,
}

impl MapView {
    fn cell_at(&self, position: Point<Pixels>) -> Point<f32> {
        let local = position - self.map_bounds.origin;
        point(
            self.origin.x + local.x.as_f32() / self.cell_px,
            self.origin.y + local.y.as_f32() / self.cell_px,
        )
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag_from = Some((event.position, self.origin));
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag_from = None;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((start, origin)) = self.drag_from
            && event.pressed_button == Some(MouseButton::Left)
        {
            let delta = event.position - start;
            self.origin = point(
                origin.x - delta.x.as_f32() / self.cell_px,
                origin.y - delta.y.as_f32() / self.cell_px,
            );
        }
        let cell = self.cell_at(event.position);
        self.hover = self.map.terrain_at(cell.x, cell.y).map(|(x, y, _)| (x, y));
        cx.notify();
    }

    /// Scales the cell size by `factor`, keeping the cell under `position` still.
    fn zoom_about(&mut self, position: Point<Pixels>, factor: f32) {
        let anchor = self.cell_at(position);
        self.cell_px = (self.cell_px * factor).clamp(1.0, 256.0);
        let local = position - self.map_bounds.origin;
        self.origin = point(
            anchor.x - local.x.as_f32() / self.cell_px,
            anchor.y - local.y.as_f32() / self.cell_px,
        );
    }

    /// A trackpad pinch: magnifyWithEvent on macOS, Direct Manipulation on
    /// Windows. `delta` is the change in magnification, 0.1 for 10% larger.
    fn on_pinch(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom_about(event.position, (1.0 + event.delta).max(0.1));
        cx.notify();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        if event.modifiers.control || event.modifiers.platform {
            self.zoom_about(event.position, (delta.y.as_f32() / 200.0).exp());
        } else {
            self.origin = point(
                self.origin.x - delta.x.as_f32() / self.cell_px,
                self.origin.y - delta.y.as_f32() / self.cell_px,
            );
        }
        cx.notify();
    }
}

impl Render for MapView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = self.paint.clone();
        let view = self.view.clone();
        let map_size = [self.map.width, self.map.height];
        let origin = self.origin;
        let cell_px = self.cell_px;
        let entity = cx.entity();
        let hover: SharedString = match self.hover {
            Some((x, y)) => {
                let terrain = self.map.terrain[(y * self.map.width + x) as usize];
                format!("({}, {}) {}", x + 1, y + 1, TERRAIN_NAMES[terrain as usize]).into()
            }
            None => "off the map".into(),
        };

        div()
            .size_full()
            .relative()
            .bg(rgb(0x202020))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |view, _| view.map_bounds = bounds);
                    },
                    move |bounds, (), window, _| {
                        let scale = window.scale_factor();
                        let tiles_per_pixel = 1.0 / (cell_px * scale);
                        let texels_per_pixel = TILE as f32 * tiles_per_pixel;
                        *view.lock().unwrap() = ViewUniform {
                            origin: [origin.x, origin.y],
                            bounds_origin: [
                                bounds.origin.x.as_f32() * scale,
                                bounds.origin.y.as_f32() * scale,
                            ],
                            tiles_per_pixel,
                            atlas_lod: texels_per_pixel.log2().clamp(0.0, (MIP_LEVELS - 1) as f32),
                            map_size,
                        };
                        window.paint_custom(bounds, paint.clone());
                    },
                )
                .size_full(),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_pinch(cx.listener(Self::on_pinch))
            // Ordinary GPUI elements over the map: a translucent panel, text, and
            // an opaque box. They must cover the map.
            .child(
                div()
                    .absolute()
                    .top_4()
                    .left_4()
                    .p_3()
                    .rounded_lg()
                    .bg(rgba(0x000000c0))
                    .text_color(rgb(0xffffff))
                    .text_sm()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(format!(
                        "Custom-paint map ({BACKEND}): one quad, one fragment shader"
                    ))
                    .child("Drag or scroll to pan; pinch or Ctrl+wheel to zoom")
                    .child(format!("{:.1} px per cell", self.cell_px))
                    .child(hover),
            )
            .child(
                div()
                    .absolute()
                    .bottom_4()
                    .right_4()
                    .size_24()
                    .rounded_md()
                    .border_2()
                    .border_color(rgb(0xffffff))
                    .bg(rgb(0x3060c0))
                    .shadow_lg(),
            )
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().collect();
    let (Some(map_path), Some(tiles_path)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: custom_paint_map <map.am1> <tiles.bmp>");
        std::process::exit(2);
    };
    let map = read_am1(map_path).expect("reading the map");
    let tiles = read_tiles(tiles_path).expect("reading the tiles");
    let map = Arc::new(map);
    let view = Arc::new(Mutex::new(ViewUniform::default()));
    let paint = painter::new_paint(map.clone(), tiles, view.clone());

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1100.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| MapView {
                    map,
                    view,
                    paint,
                    origin: point(0.0, 0.0),
                    cell_px: 32.0,
                    drag_from: None,
                    hover: None,
                    map_bounds: Bounds::default(),
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
