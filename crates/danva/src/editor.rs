use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use danva_core::{
    AssetId, DEFAULT_PRESET_INDEX, Document, History, Node, NodeContent, NodeId, PALETTE, PRESETS,
    Point as DocPoint, Preset, Rect, ResizeHandle, Rgba8, ShapeKind, SnapGuide, snap_move,
    snap_resize,
};
use gpui::{
    Bounds, Context, CursorStyle, DevicePixels, Div, ExternalPaths, FocusHandle, FontWeight,
    KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, RenderImage, ScrollDelta, ScrollEvent, Stateful, SvgSize, Window, canvas, div,
    point, prelude::*, px, rgb, size,
};

use crate::assets::AssetStore;
use crate::canvas::{self, CanvasSnapshot, DraftShape, Viewport};
use crate::models;
use crate::theme;

const MIN_SHAPE_PX: f32 = 8.0;
const SNAP_SCREEN_PX: f32 = 6.0;
const MIN_ZOOM: f32 = 0.02;
const MAX_ZOOM: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoticeTone {
    Error,
    Info,
    Success,
}

impl NoticeTone {
    fn color(self) -> u32 {
        match self {
            Self::Error => theme::DANGER,
            Self::Info => theme::ACCENT,
            Self::Success => theme::OK,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Select,
    Rectangle,
    Ellipse,
    Hand,
}

impl Tool {
    const ALL: [Self; 4] = [Self::Select, Self::Rectangle, Self::Ellipse, Self::Hand];

    fn key(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Rectangle => "rectangle",
            Self::Ellipse => "ellipse",
            Self::Hand => "hand",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Select => "↖",
            Self::Rectangle => "▭",
            Self::Ellipse => "◯",
            Self::Hand => "✥",
        }
    }
}

#[derive(Clone, Default)]
enum DragState {
    #[default]
    None,
    Pan {
        start_mouse: Point<Pixels>,
        start_pan: Point<Pixels>,
    },
    Create {
        start: DocPoint,
        current: DocPoint,
        kind: ShapeKind,
        before: Document,
    },
    Move {
        node_id: NodeId,
        start_mouse: DocPoint,
        original: Rect,
        before: Document,
    },
    Resize {
        node_id: NodeId,
        handle: ResizeHandle,
        original: Rect,
        before: Document,
    },
}

struct DownloadState {
    model: &'static models::ModelInfo,
    received: Arc<AtomicU64>,
    total: u64,
    done: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
}

struct BackgroundJob {
    node_id: NodeId,
    source_id: AssetId,
    source_name: String,
    done: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<image::RgbaImage, String>>>>,
}

struct VectorJob {
    node_id: NodeId,
    source_id: AssetId,
    source_name: String,
    done: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<danva_ai::VectorImage, String>>>>,
}

struct UpscaleJob {
    node_id: NodeId,
    source_id: AssetId,
    source_name: String,
    scale: f32,
    progress: Arc<AtomicU32>,
    done: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<image::RgbaImage, String>>>>,
}

struct PipelineOutput {
    cutout: image::RgbaImage,
    vector: danva_ai::VectorImage,
}

struct PipelineJob {
    node_id: NodeId,
    source_id: AssetId,
    source_name: String,
    scale: f32,
    stage: Arc<AtomicU8>,
    progress: Arc<AtomicU32>,
    done: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<PipelineOutput, String>>>>,
}

impl DragState {
    fn is_active(&self) -> bool {
        !matches!(self, Self::None)
    }

    fn before_document(&self) -> Option<&Document> {
        match self {
            Self::Create { before, .. }
            | Self::Move { before, .. }
            | Self::Resize { before, .. } => Some(before),
            _ => None,
        }
    }
}

pub struct Editor {
    doc: Document,
    assets: AssetStore,
    history: History,
    tool: Tool,
    selection: Option<NodeId>,
    hover_node: Option<NodeId>,
    hover_handle: Option<ResizeHandle>,
    drag: DragState,
    guides: Vec<SnapGuide>,
    cursor_doc: DocPoint,
    space_down: bool,
    show_print_guides: bool,
    preset_index: usize,
    notice: Option<String>,
    notice_tone: NoticeTone,
    settings_open: bool,
    download: Option<DownloadState>,
    background_job: Option<BackgroundJob>,
    vector_job: Option<VectorJob>,
    upscale_job: Option<UpscaleJob>,
    pipeline_job: Option<PipelineJob>,
    viewport: Rc<Cell<Viewport>>,
    auto_fit: Rc<Cell<bool>>,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus_handle: FocusHandle,
}

impl Editor {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        initial_image: Option<PathBuf>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        window.set_window_title("Danva — Editor de diseño");

        let mut editor = Self {
            doc: danva_core::presets::default_document(),
            assets: AssetStore::default(),
            history: History::new(120),
            tool: Tool::Select,
            selection: None,
            hover_node: None,
            hover_handle: None,
            drag: DragState::None,
            guides: Vec::new(),
            cursor_doc: DocPoint::default(),
            space_down: false,
            show_print_guides: PRESETS[DEFAULT_PRESET_INDEX].is_print(),
            preset_index: DEFAULT_PRESET_INDEX,
            notice: None,
            notice_tone: NoticeTone::Error,
            settings_open: false,
            download: None,
            background_job: None,
            vector_job: None,
            upscale_job: None,
            pipeline_job: None,
            viewport: Rc::new(Cell::new(Viewport::default())),
            auto_fit: Rc::new(Cell::new(true)),
            canvas_bounds: Rc::new(Cell::new(None)),
            focus_handle,
        };

        if let Some(path) = initial_image
            && let Err(error) = editor.import_image_path(&path)
        {
            editor.set_notice(error, NoticeTone::Error);
        }

        editor
    }

    fn set_notice(&mut self, message: impl Into<String>, tone: NoticeTone) {
        self.notice = Some(message.into());
        self.notice_tone = tone;
    }

    fn clear_notice(&mut self) {
        self.notice = None;
    }

    fn import_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_active() {
            self.cancel_drag(cx);
        }
        let Some(path) = pick_image_path() else {
            return;
        };
        match self.import_image_path(&path) {
            Ok(()) => {
                window.focus(&self.focus_handle, cx);
                cx.notify();
            }
            Err(error) => {
                self.set_notice(error, NoticeTone::Error);
                cx.notify();
            }
        }
    }

    fn handle_file_drop(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drag.is_active() {
            self.cancel_drag(cx);
        }

        let mut last_error = None;
        let mut imported = false;
        for path in paths.paths().iter().filter(|path| path.is_file()) {
            match self.import_image_path(path) {
                Ok(()) => {
                    imported = true;
                    break;
                }
                Err(error) => last_error = Some(error),
            }
        }

        if imported {
            self.clear_notice();
            window.focus(&self.focus_handle, cx);
        } else {
            self.notice =
                Some(last_error.unwrap_or_else(|| {
                    "Suelta una imagen PNG, JPG, WebP, BMP o TIFF.".to_string()
                }));
        }
        cx.notify();
    }

    fn import_image_path(&mut self, path: &Path) -> Result<(), String> {
        let asset = self.assets.import_file(path)?;
        let source_name = Path::new(&asset.name)
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("Imagen");
        let name: String = source_name.chars().take(32).collect();

        let max_width = self.doc.width * 0.60;
        let max_height = self.doc.height * 0.60;
        let scale = (max_width / asset.width as f32)
            .min(max_height / asset.height as f32)
            .min(1.0);
        let width = asset.width as f32 * scale;
        let height = asset.height as f32 * scale;
        let rect = Rect::new(
            (self.doc.width - width) / 2.0,
            (self.doc.height - height) / 2.0,
            width,
            height,
        );

        let before = self.doc.clone();
        let id = self.doc.add_image(asset.id.clone(), rect, name);
        self.history.record(before);
        self.selection = Some(id);
        self.hover_node = Some(id);
        self.hover_handle = None;
        self.tool = Tool::Select;
        self.clear_notice();
        Ok(())
    }

    fn top_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let zoom = self.viewport_for_display(window).zoom;
        let preset = PRESETS[self.preset_index];
        let can_undo = self.history.can_undo();
        let can_redo = self.history.can_redo();

        div()
            .flex_none()
            .h(px(theme::TOPBAR_H))
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .bg(rgb(theme::PANEL))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(28.0))
                            .rounded_lg()
                            .bg(rgb(theme::ACCENT))
                            .flex()
                            .justify_center()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::WHITE))
                                    .child("D"),
                            ),
                    )
                    .child(div().text_sm().font_weight(FontWeight::BOLD).child("DANVA")),
            )
            .child(div().w(px(1.0)).h(px(24.0)).bg(rgb(theme::BORDER)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.doc.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(format!("{} · {}", preset.label, preset.detail)),
                    ),
            )
            .child(div().flex_1())
            .child(self.icon_button("settings", "⚙", 30.0, true, cx, Self::open_settings))
            .child(div().w(px(1.0)).h(px(22.0)).bg(rgb(theme::BORDER)))
            .child(self.icon_button("undo", "↶", 30.0, can_undo, cx, Self::undo))
            .child(self.icon_button("redo", "↷", 30.0, can_redo, cx, Self::redo))
            .child(div().w(px(1.0)).h(px(22.0)).bg(rgb(theme::BORDER)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(theme::PANEL_ALT))
                    .child(self.icon_button("zoom-out", "−", 24.0, true, cx, Self::zoom_out))
                    .child(
                        div()
                            .w(px(46.0))
                            .flex()
                            .justify_center()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(format!("{:.0}%", zoom * 100.0)),
                    )
                    .child(self.icon_button("zoom-in", "+", 24.0, true, cx, Self::zoom_in))
                    .child(div().w(px(1.0)).h(px(16.0)).bg(rgb(theme::BORDER)))
                    .child(
                        div()
                            .id("fit")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .text_color(rgb(theme::TEXT))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme::PANEL_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| this.fit_view(cx)))
                            .child("Ajustar"),
                    ),
            )
    }

    fn tool_rail(&self, cx: &mut Context<Self>) -> Div {
        let mut rail = div()
            .flex_none()
            .w(px(theme::RAIL_W))
            .h_full()
            .bg(rgb(theme::PANEL))
            .flex()
            .flex_col()
            .items_center()
            .py_3()
            .gap_2();

        for tool in Tool::ALL {
            let active = self.tool == tool;
            rail = rail.child(
                div()
                    .id(tool.key())
                    .size(px(38.0))
                    .flex()
                    .justify_center()
                    .items_center()
                    .rounded_lg()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(active, |button| {
                        button
                            .bg(rgb(theme::ACCENT))
                            .text_color(rgb(theme::WHITE))
                            .hover(|style| style.bg(rgb(theme::ACCENT_HOVER)))
                    })
                    .when(!active, |button| {
                        button.text_color(rgb(theme::MUTED)).hover(|style| {
                            style
                                .bg(rgb(theme::PANEL_HOVER))
                                .text_color(rgb(theme::TEXT))
                        })
                    })
                    .cursor_pointer()
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.set_tool(tool, window, cx)),
                    )
                    .child(tool.glyph()),
            );
        }

        rail.child(div().flex_1())
            .child(div().text_xs().text_color(rgb(theme::DIM)).child("v0.1"))
    }

    fn left_panel(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = div()
            .flex_none()
            .w(px(theme::LEFT_W))
            .h_full()
            .bg(rgb(theme::PANEL))
            .flex()
            .flex_col()
            .overflow_hidden();

        panel = panel.child(section_header("FORMATOS"));
        for (index, preset) in PRESETS.iter().enumerate() {
            panel = panel.child(self.preset_row(index, *preset, cx));
        }

        panel = panel.child(
            div()
                .id("import-image")
                .mx_2()
                .mb_2()
                .h(px(38.0))
                .px_3()
                .rounded_md()
                .bg(rgb(theme::ACCENT_SOFT))
                .border_1()
                .border_color(rgb(theme::ACCENT))
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::PANEL_HOVER)))
                .on_click(cx.listener(|this, _, window, cx| this.import_image(window, cx)))
                .child("+")
                .child("Importar imagen")
                .child(div().flex_1())
                .child(div().text_xs().text_color(rgb(theme::MUTED)).child("I")),
        );

        panel = panel.child(hdivider());
        panel = panel.child(layers_header(self.doc.nodes.len()));

        let mut layers = div()
            .id("layers-scroll")
            .flex_1()
            .overflow_y_scroll()
            .px_2()
            .pb_2();
        if self.doc.nodes.is_empty() {
            layers = layers.child(
                div()
                    .px_2()
                    .py_3()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(
                        "Arrastra una imagen aquí, usa I o el botón.\n\
                         R = rectángulo · O = elipse",
                    ),
            );
        } else {
            for node in self.doc.nodes.iter().rev() {
                layers = layers.child(self.layer_row(node, cx));
            }
        }
        panel = panel.child(layers);
        panel = panel.child(hdivider());
        panel.child(self.print_guides_row(cx))
    }

    fn preset_row(&self, index: usize, preset: Preset, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.preset_index == index;
        div()
            .id(("preset", index))
            .mx_2()
            .mb_1()
            .px_2()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(if active {
                rgb(theme::ACCENT)
            } else {
                rgb(theme::PANEL)
            })
            .when(active, |row| row.bg(rgb(theme::ACCENT_SOFT)))
            .when(!active, |row| {
                row.hover(|style| style.bg(rgb(theme::PANEL_HOVER)))
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.apply_preset(index, window, cx)))
            .child(
                div()
                    .text_sm()
                    .when(active, |label| label.font_weight(FontWeight::SEMIBOLD))
                    .child(preset.label),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(preset.detail),
            )
    }

    fn layer_row(&self, node: &Node, cx: &mut Context<Self>) -> Stateful<Div> {
        let selected = self.selection == Some(node.id);
        let node_id = node.id;
        let visible = node.visible;
        div()
            .id(("layer", node.id as usize))
            .h(px(34.0))
            .px_2()
            .rounded_md()
            .flex()
            .items_center()
            .gap_2()
            .when(selected, |row| row.bg(rgb(theme::ACCENT_SOFT)))
            .when(!selected, |row| {
                row.hover(|style| style.bg(rgb(theme::PANEL_HOVER)))
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.select_node(node_id, window, cx)))
            .child(
                div()
                    .w(px(18.0))
                    .text_sm()
                    .text_color(if visible {
                        rgb(theme::TEXT)
                    } else {
                        rgb(theme::DIM)
                    })
                    .child(node.glyph()),
            )
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(if visible {
                        rgb(theme::TEXT)
                    } else {
                        rgb(theme::DIM)
                    })
                    .child(node.name.clone()),
            )
            .child(
                div()
                    .id(("eye", node.id as usize))
                    .size(px(20.0))
                    .flex()
                    .justify_center()
                    .items_center()
                    .rounded_sm()
                    .text_xs()
                    .text_color(if visible {
                        rgb(theme::MUTED)
                    } else {
                        rgb(theme::DIM)
                    })
                    .hover(|style| {
                        style
                            .bg(rgb(theme::PANEL_HOVER))
                            .text_color(rgb(theme::TEXT))
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_visibility(node_id, cx);
                    }))
                    .child(if visible { "●" } else { "○" }),
            )
    }

    fn print_guides_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let enabled = self.show_print_guides;
        let bleed = self.doc.bleed_mm;
        let safe = self.doc.safe_mm;
        let detail = if bleed > 0.0 || safe > 0.0 {
            format!("Sangrado {bleed:.0} mm · Seguro {safe:.0} mm")
        } else {
            "Formato digital".to_string()
        };

        div()
            .id("print-guides")
            .mx_2()
            .my_2()
            .p_2()
            .rounded_md()
            .bg(rgb(theme::PANEL_ALT))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::PANEL_HOVER)))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_print_guides(cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Guías de impresión"),
                    )
                    .child(div().text_xs().text_color(rgb(theme::MUTED)).child(detail)),
            )
            .child(
                div()
                    .w(px(30.0))
                    .h(px(16.0))
                    .rounded_full()
                    .px(px(2.0))
                    .flex()
                    .items_center()
                    .when(enabled, |toggle| {
                        toggle.bg(rgb(theme::ACCENT)).justify_end()
                    })
                    .when(!enabled, |toggle| {
                        toggle.bg(rgb(theme::PANEL_HOVER)).justify_start()
                    })
                    .child(div().size(px(12.0)).rounded_full().bg(if enabled {
                        rgb(theme::WHITE)
                    } else {
                        rgb(theme::MUTED)
                    })),
            )
    }

    fn right_panel(&self, cx: &mut Context<Self>) -> Div {
        let content = match self.selection.and_then(|id| self.doc.node(id)) {
            Some(node) => self.inspector_for(node, cx),
            None => self.inspector_empty(),
        };

        div()
            .flex_none()
            .w(px(theme::RIGHT_W))
            .h_full()
            .bg(rgb(theme::PANEL))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(section_header("PROPIEDADES"))
            .child(
                div()
                    .id("inspector-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(content),
            )
    }

    fn inspector_for(&self, node: &Node, cx: &mut Context<Self>) -> Div {
        let name = node.name.clone();
        let label = node.label();
        let glyph = node.glyph();
        let rect = node.rect;
        let content = node.content.clone();

        let mut panel = div().px_3().pb_4().flex().flex_col().gap_3();

        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .size(px(30.0))
                        .rounded_md()
                        .bg(rgb(theme::PANEL_ALT))
                        .flex()
                        .justify_center()
                        .items_center()
                        .text_sm()
                        .child(glyph),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name),
                        )
                        .child(div().text_xs().text_color(rgb(theme::MUTED)).child(label)),
                ),
        );

        panel = panel.child(property_grid(rect));

        match content {
            NodeContent::Shape { kind, fill } => {
                panel = panel.child(inspector_label("RELLENO", Some(fill.to_hex())));
                let mut swatches = div().flex().flex_wrap().gap_2();
                for (index, color) in PALETTE.iter().enumerate() {
                    let selected = *color == fill;
                    swatches = swatches.child(
                        div()
                            .id(("swatch", index))
                            .size(px(24.0))
                            .rounded_md()
                            .bg(canvas::rgba_to_gpui(*color))
                            .border_1()
                            .border_color(if selected {
                                rgb(theme::WHITE)
                            } else {
                                rgb(theme::BORDER)
                            })
                            .when(selected, |swatch| {
                                swatch.border_2().border_color(rgb(theme::ACCENT))
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.set_fill(*color, cx))),
                    );
                }
                panel = panel.child(swatches);

                if matches!(kind, ShapeKind::Rectangle { .. }) {
                    let radius = kind.corner_radius();
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child("Redondeo"),
                            )
                            .child(self.mini_button("radius-down", "−", cx, Self::radius_down))
                            .child(
                                div()
                                    .w(px(34.0))
                                    .text_xs()
                                    .text_center()
                                    .child(format!("{radius:.0}")),
                            )
                            .child(self.mini_button("radius-up", "+", cx, Self::radius_up)),
                    );
                }
            }
            NodeContent::Image(image) => {
                panel = panel.child(self.image_info(&image, rect));
                panel = panel.child(self.ai_card(&image, rect, cx));
            }
        }

        panel = panel.child(div().h(px(1.0)).w_full().bg(rgb(theme::BORDER)));
        panel = panel.child(inspector_label("ORDEN", None));
        panel = panel.child(
            div()
                .flex()
                .gap_2()
                .child(self.action_button(
                    "forward",
                    "Traer al frente",
                    false,
                    cx,
                    Self::bring_forward,
                ))
                .child(self.action_button(
                    "backward",
                    "Enviar al fondo",
                    false,
                    cx,
                    Self::send_backward,
                )),
        );
        panel = panel.child(
            div()
                .flex()
                .gap_2()
                .child(self.action_button(
                    "duplicate",
                    "Duplicar",
                    false,
                    cx,
                    Self::duplicate_selection,
                ))
                .child(self.action_button(
                    "delete-node",
                    "Eliminar",
                    true,
                    cx,
                    Self::delete_selection,
                )),
        );
        panel = panel.child(
            div()
                .text_xs()
                .text_color(rgb(theme::DIM))
                .child("Ctrl+Z deshace · Supr elimina"),
        );

        panel
    }

    fn ai_card(&self, image: &danva_core::ImageContent, rect: Rect, cx: &mut Context<Self>) -> Div {
        let installed = models::is_installed(&models::U2NET);
        let upscaler_installed = models::is_installed(&models::REALESRGAN);
        let background_busy = self.background_job.is_some();
        let vector_busy = self.vector_job.is_some();
        let upscale_busy = self.upscale_job.is_some();
        let pipeline_busy = self.pipeline_job.is_some();
        let ai_busy = background_busy || vector_busy || upscale_busy || pipeline_busy;
        let vector = image
            .vector
            .as_ref()
            .and_then(|id| self.assets.get_vector(id));
        let asset = self.assets.get(&image.asset);
        let effective = asset
            .map(|asset| effective_dpi(asset.width, self.doc.dpi, rect.width))
            .unwrap_or(0.0);
        let suggested_scale = asset
            .map(|asset| ((rect.width * 300.0 / self.doc.dpi) / asset.width as f32).clamp(1.0, 4.0))
            .unwrap_or(2.0);
        let pipeline_scale = if suggested_scale > 2.0 { 4.0 } else { 2.0 };
        let pipeline_possible = installed
            && upscaler_installed
            && vector.is_none()
            && asset.is_some_and(|asset| {
                u64::from(asset.width) * u64::from(asset.height) * 16
                    <= danva_ai::MAX_UPSCALE_PIXELS
            });

        let background_status = if background_busy {
            ("Procesando…", theme::ACCENT)
        } else if ai_busy {
            ("Espera…", theme::DIM)
        } else if installed {
            ("U2-Net listo", theme::OK)
        } else {
            ("Modelo no instalado", theme::DIM)
        };

        let mut pipeline_panel = div()
            .p_3()
            .rounded_md()
            .bg(rgb(theme::ACCENT_SOFT))
            .border_1()
            .border_color(rgb(theme::ACCENT))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT))
                            .child("FLUJO COMPLETO"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if pipeline_possible {
                                rgb(theme::OK)
                            } else {
                                rgb(theme::DIM)
                            })
                            .child(if pipeline_busy {
                                "En curso"
                            } else if vector.is_some() {
                                "SVG listo"
                            } else if pipeline_possible {
                                "Listo"
                            } else {
                                "Pendiente"
                            }),
                    ),
            )
            .child(div().text_xs().text_color(rgb(theme::MUTED)).child(format!(
                "Upscale ×{pipeline_scale:.0} → quitar fondo → vectorizar SVG, en un solo paso."
            )));

        if let Some(job) = &self.pipeline_job {
            let stage = job.stage.load(Ordering::Relaxed);
            let progress = job.progress.load(Ordering::Relaxed) as f32 / 10.0;
            pipeline_panel = pipeline_panel.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::ACCENT))
                    .child(if stage == 0 {
                        format!("Paso 1/3 · Upscale {progress:.0}%")
                    } else {
                        format!("Paso {}/3 · {}…", stage + 1, pipeline_stage_label(stage))
                    }),
            );
            if stage == 0 {
                pipeline_panel = pipeline_panel.child(
                    div()
                        .w_full()
                        .h(px(6.0))
                        .rounded_full()
                        .bg(rgb(theme::PANEL_HOVER))
                        .child(
                            div()
                                .w(px(240.0 * (progress / 100.0).clamp(0.0, 1.0)))
                                .h_full()
                                .rounded_full()
                                .bg(rgb(theme::ACCENT)),
                        ),
                );
            }
        } else if vector.is_some() {
            pipeline_panel = pipeline_panel.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::DIM))
                    .child("Esta capa ya está vectorizada."),
            );
        } else if !installed || !upscaler_installed {
            let missing = match (installed, upscaler_installed) {
                (false, false) => "U2-Net y Real-ESRGAN",
                (false, true) => "U2-Net",
                (true, false) => "Real-ESRGAN",
                (true, true) => "",
            };
            pipeline_panel = pipeline_panel.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(format!("Instala {missing} en Ajustes → Modelos de IA.")),
            );
        } else if !pipeline_possible {
            pipeline_panel =
                pipeline_panel.child(div().text_xs().text_color(rgb(theme::WARN)).child(
                    "La imagen es demasiado grande para este flujo (límite ~2 MP de origen).",
                ));
        } else if ai_busy {
            pipeline_panel = pipeline_panel.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::DIM))
                    .child("Espera a que termine el trabajo actual."),
            );
        } else {
            pipeline_panel = pipeline_panel.child(
                div()
                    .id("run-pipeline")
                    .w_full()
                    .h(px(36.0))
                    .flex()
                    .justify_center()
                    .items_center()
                    .rounded_md()
                    .bg(rgb(theme::ACCENT))
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::WHITE))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::ACCENT_HOVER)))
                    .on_click(cx.listener(|this, _, _, cx| this.run_pipeline(cx)))
                    .child(format!("Procesar todo · ×{pipeline_scale:.0}")),
            );
        }

        let mut card = div()
            .p_3()
            .rounded_lg()
            .bg(rgb(theme::PANEL_ALT))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::MUTED))
                    .child("IA LOCAL"),
            )
            .child(pipeline_panel)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Quitar fondo"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(background_status.1))
                            .child(background_status.0),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(if installed {
                        "Recorte local con transparencia. El original se conserva."
                    } else {
                        "El modelo U2-Net (176 MB) se descarga bajo demanda."
                    }),
            );

        if installed && !ai_busy {
            card = card.child(div().flex().gap_2().child(self.action_button(
                "remove-background",
                "Quitar fondo",
                false,
                cx,
                Self::remove_background,
            )));
            if image.original.is_some() {
                card = card.child(div().flex().gap_2().child(self.action_button(
                    "restore-original",
                    "Restaurar original",
                    false,
                    cx,
                    Self::restore_image_original,
                )));
            }
        }

        let upscale_status = if vector.is_some() {
            ("Vectorial", theme::OK)
        } else if upscale_busy {
            ("Procesando…", theme::ACCENT)
        } else if upscaler_installed {
            ("Real-ESRGAN listo", theme::OK)
        } else {
            ("Modelo no instalado", theme::DIM)
        };

        card = card
            .child(div().h(px(1.0)).w_full().bg(rgb(theme::BORDER)))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Subir resolución"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(upscale_status.1))
                            .child(upscale_status.0),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child("Real-ESRGAN 4× por mosaicos. Conserva la transparencia."),
            );

        if vector.is_some() {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::DIM))
                    .child("Esta capa ya es vectorial; el SVG no necesita upscale."),
            );
        } else if let Some(job) = &self.upscale_job {
            let progress = job.progress.load(Ordering::Relaxed) as f32 / 10.0;
            card = card
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::ACCENT))
                        .child(format!("Upscale ×{:.0} · {progress:.0}%", job.scale)),
                )
                .child(
                    div()
                        .w(px(220.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(rgb(theme::PANEL_HOVER))
                        .child(
                            div()
                                .w(px(220.0 * (progress / 100.0).clamp(0.0, 1.0)))
                                .h_full()
                                .rounded_full()
                                .bg(rgb(theme::ACCENT)),
                        ),
                );
        } else if !ai_busy {
            if upscaler_installed {
                if let Some(asset) = asset {
                    let upscale_possible = u64::from(asset.width) * u64::from(asset.height) * 16
                        <= danva_ai::MAX_UPSCALE_PIXELS;
                    if upscale_possible {
                        let target_hint = if effective >= 300.0 {
                            "300 dpi cubierto. Puedes añadir detalle con 2× o 4×.".to_string()
                        } else if suggested_scale >= 3.99 {
                            "Para 300 dpi necesitas ×4.".to_string()
                        } else {
                            format!("Para 300 dpi necesitas ×{suggested_scale:.1}.")
                        };
                        card = card
                            .child(div().text_xs().text_color(rgb(theme::DIM)).child(format!(
                                "2× → {} × {} · 4× → {} × {}",
                                asset.width * 2,
                                asset.height * 2,
                                asset.width * 4,
                                asset.height * 4
                            )))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(target_hint),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(self.action_button(
                                        "upscale-2x",
                                        "Upscalear 2×",
                                        false,
                                        cx,
                                        Self::upscale_2x,
                                    ))
                                    .child(self.action_button(
                                        "upscale-4x",
                                        "Upscalear 4×",
                                        false,
                                        cx,
                                        Self::upscale_4x,
                                    )),
                            );
                    } else {
                        card = card.child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::WARN))
                                .child("La imagen ya es demasiado grande para otro upscale por IA (límite ~2 MP de origen)."),
                        );
                    }
                }
            } else {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::DIM))
                        .child("Descarga Real-ESRGAN (34 MB) en Ajustes → Modelos de IA."),
                );
            }
        }

        let vector_status = if vector_busy {
            ("Vectorizando…", theme::ACCENT)
        } else if vector.is_some() {
            ("SVG listo", theme::OK)
        } else {
            ("Sin vector", theme::DIM)
        };

        card = card
            .child(div().h(px(1.0)).w_full().bg(rgb(theme::BORDER)))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Vectorizar"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(vector_status.1))
                            .child(vector_status.0),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(if vector.is_some() {
                        "SVG nítido para franelas, tazas y logos. Guarda el archivo o restaura el original."
                    } else if image.original.is_some() {
                        "VTracer local convierte el recorte en curvas. No requiere modelo."
                    } else {
                        "VTracer local convierte la imagen en curvas. Si tiene fondo, quítalo antes de imprimir."
                    }),
            );

        if vector_busy {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::ACCENT))
                    .child("Trazando curvas en segundo plano…"),
            );
        } else if !ai_busy {
            if let Some(vector) = vector {
                card = card
                    .child(div().flex().gap_2().child(self.action_button(
                        "save-svg",
                        "Guardar SVG…",
                        false,
                        cx,
                        Self::save_vector_svg,
                    )))
                    .child(div().text_xs().text_color(rgb(theme::DIM)).child(format!(
                        "SVG · {:.0} KB · {} × {}",
                        vector.svg.len() as f64 / 1024.0,
                        vector.width,
                        vector.height
                    )));
            } else {
                card = card.child(div().flex().gap_2().child(self.action_button(
                    "vectorize",
                    "Vectorizar SVG",
                    false,
                    cx,
                    Self::vectorize_image,
                )));
            }
        }

        card
    }

    fn remove_background(&mut self, cx: &mut Context<Self>) {
        if self.background_job.is_some()
            || self.vector_job.is_some()
            || self.upscale_job.is_some()
            || self.pipeline_job.is_some()
        {
            self.set_notice("Ya hay un trabajo de IA en curso.", NoticeTone::Error);
            cx.notify();
            return;
        }
        let Some(id) = self.selection else {
            return;
        };
        let Some(node) = self.doc.node(id) else {
            return;
        };
        let NodeContent::Image(image) = &node.content else {
            return;
        };
        let source_id = image.asset.clone();
        let Some(source) = self.assets.get(&source_id).cloned() else {
            self.set_notice("No se encontró el asset de la imagen.", NoticeTone::Error);
            cx.notify();
            return;
        };
        if !models::is_installed(&models::U2NET) {
            self.notice =
                Some("U2-Net no está instalado. Abre Ajustes → Modelos de IA.".to_string());
            cx.notify();
            return;
        }
        let Some(model_path) = models::model_path(&models::U2NET) else {
            self.set_notice("No se encontró la carpeta de modelos.", NoticeTone::Error);
            cx.notify();
            return;
        };

        let output = std::env::temp_dir()
            .join("opencode")
            .join(format!("danva-background-{id}.png"));
        if let Some(parent) = output.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let done = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let job_done = done.clone();
        let job_result = result.clone();
        let source_path = source.path.clone();
        let output_path = output.clone();
        std::thread::spawn(move || {
            let inference = danva_ai::remove_background(&model_path, &source_path, &output_path)
                .map_err(|error| format!("U2-Net falló: {error:#}"))
                .and_then(|()| {
                    image::open(&output_path)
                        .map(|cutout| cutout.to_rgba8())
                        .map_err(|error| format!("No se pudo leer el recorte: {error}"))
                });
            let _ = std::fs::remove_file(&output_path);
            if let Ok(mut slot) = job_result.lock() {
                *slot = Some(inference);
            }
            job_done.store(true, Ordering::SeqCst);
        });

        self.background_job = Some(BackgroundJob {
            node_id: id,
            source_id,
            source_name: source.name.clone(),
            done,
            result,
        });
        self.set_notice("Quitando fondo con U2-Net…", NoticeTone::Info);
        cx.notify();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let finished = this
                    .update(cx, |editor, cx| {
                        let finished = editor.poll_background_job();
                        if finished {
                            cx.notify();
                        }
                        finished
                    })
                    .unwrap_or(true);
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_background_job(&mut self) -> bool {
        let Some(job) = &self.background_job else {
            return true;
        };
        if !job.done.load(Ordering::SeqCst) {
            return false;
        }

        let result = job.result.lock().ok().and_then(|mut slot| slot.take());
        let node_id = job.node_id;
        let source_id = job.source_id.clone();
        let source_name = job.source_name.clone();
        self.background_job = None;

        let Some(result) = result else {
            self.set_notice("La inferencia no devolvió resultado.", NoticeTone::Error);
            return true;
        };
        let rgba = match result {
            Ok(rgba) => rgba,
            Err(error) => {
                self.set_notice(error, NoticeTone::Error);
                return true;
            }
        };

        let still_target = self
            .doc
            .node(node_id)
            .is_some_and(|node| match &node.content {
                NodeContent::Image(image) => image.asset == source_id,
                _ => false,
            });
        if !still_target {
            self.set_notice(
                "La imagen cambió; el recorte se descartó.",
                NoticeTone::Info,
            );
            return true;
        }

        match self
            .assets
            .insert_rgba(format!("{source_name} (sin fondo)"), rgba)
        {
            Ok(derived) => {
                let before = self.doc.clone();
                let mut changed = false;
                if let Some(node) = self.doc.node_mut(node_id)
                    && let NodeContent::Image(image) = &mut node.content
                {
                    let original = image.original.clone().unwrap_or_else(|| source_id.clone());
                    image.original = Some(original);
                    image.asset = derived.id.clone();
                    image.mask = None;
                    image.vector = None;
                    changed = true;
                }
                if changed {
                    self.history.record(before);
                    self.set_notice("Fondo quitado con U2-Net", NoticeTone::Success);
                }
            }
            Err(error) => self.set_notice(error, NoticeTone::Error),
        }
        true
    }

    fn vectorize_image(&mut self, cx: &mut Context<Self>) {
        if self.background_job.is_some()
            || self.vector_job.is_some()
            || self.upscale_job.is_some()
            || self.pipeline_job.is_some()
        {
            self.set_notice("Ya hay un trabajo de IA en curso.", NoticeTone::Error);
            cx.notify();
            return;
        }
        let Some(id) = self.selection else {
            return;
        };
        let Some(node) = self.doc.node(id) else {
            return;
        };
        let NodeContent::Image(image) = &node.content else {
            return;
        };
        if image.vector.is_some() {
            self.set_notice(
                "Esta imagen ya tiene un SVG. Restaura el original para volver a vectorizar.",
                NoticeTone::Info,
            );
            cx.notify();
            return;
        }
        let source_id = image.asset.clone();
        let source_name = node.name.clone();
        let Some(source) = self.assets.get(&source_id).cloned() else {
            self.set_notice(
                "No se encontró el asset original de la imagen.",
                NoticeTone::Error,
            );
            cx.notify();
            return;
        };

        let done = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let job_done = done.clone();
        let job_result = result.clone();
        let source_path = source.path.clone();
        std::thread::spawn(move || {
            let vector = danva_ai::vectorize(&source_path)
                .map_err(|error| format!("VTracer falló: {error:#}"));
            if let Ok(mut slot) = job_result.lock() {
                *slot = Some(vector);
            }
            job_done.store(true, Ordering::SeqCst);
        });

        self.vector_job = Some(VectorJob {
            node_id: id,
            source_id,
            source_name,
            done,
            result,
        });
        self.set_notice("Vectorizando con VTracer…", NoticeTone::Info);
        cx.notify();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let finished = this
                    .update(cx, |editor, cx| {
                        let finished = editor.poll_vector_job(cx);
                        if finished {
                            cx.notify();
                        }
                        finished
                    })
                    .unwrap_or(true);
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_vector_job(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(job) = &self.vector_job else {
            return true;
        };
        if !job.done.load(Ordering::SeqCst) {
            return false;
        }

        let result = job.result.lock().ok().and_then(|mut slot| slot.take());
        let node_id = job.node_id;
        let source_id = job.source_id.clone();
        let source_name = job.source_name.clone();
        self.vector_job = None;

        let Some(result) = result else {
            self.set_notice("VTracer no devolvió resultado.", NoticeTone::Error);
            return true;
        };
        let vector = match result {
            Ok(vector) => vector,
            Err(error) => {
                self.set_notice(error, NoticeTone::Error);
                return true;
            }
        };

        let still_target = self
            .doc
            .node(node_id)
            .is_some_and(|node| match &node.content {
                NodeContent::Image(image) => image.asset == source_id,
                _ => false,
            });
        if !still_target {
            self.set_notice("La imagen cambió; el SVG se descartó.", NoticeTone::Info);
            return true;
        }

        let preview = match self.rasterize_svg(cx, &vector.svg, vector.width, vector.height) {
            Ok(preview) => preview,
            Err(error) => {
                self.set_notice(error, NoticeTone::Error);
                return true;
            }
        };
        let vector_asset = match self
            .assets
            .insert_svg(vector.svg, vector.width, vector.height)
        {
            Ok(asset) => asset,
            Err(error) => {
                self.set_notice(error, NoticeTone::Error);
                return true;
            }
        };
        let preview_asset = match self
            .assets
            .insert_rgba(format!("{source_name} (vector)"), preview)
        {
            Ok(asset) => asset,
            Err(error) => {
                self.set_notice(error, NoticeTone::Error);
                return true;
            }
        };

        let before = self.doc.clone();
        let mut changed = false;
        if let Some(node) = self.doc.node_mut(node_id)
            && let NodeContent::Image(image) = &mut node.content
        {
            let original = image.original.clone().unwrap_or_else(|| source_id.clone());
            image.original = Some(original);
            image.asset = preview_asset.id.clone();
            image.mask = None;
            image.vector = Some(vector_asset.id.clone());
            changed = true;
        }
        if changed {
            self.history.record(before);
            self.set_notice(
                format!("SVG generado en {}", vector_asset.path.display()),
                NoticeTone::Success,
            );
        }
        true
    }

    fn upscale_2x(&mut self, cx: &mut Context<Self>) {
        self.upscale_with_scale(2.0, cx);
    }

    fn upscale_4x(&mut self, cx: &mut Context<Self>) {
        self.upscale_with_scale(4.0, cx);
    }

    fn upscale_with_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        if self.background_job.is_some()
            || self.vector_job.is_some()
            || self.upscale_job.is_some()
            || self.pipeline_job.is_some()
        {
            self.set_notice("Ya hay un trabajo de IA en curso.", NoticeTone::Error);
            cx.notify();
            return;
        }
        let Some(id) = self.selection else {
            return;
        };
        let Some(node) = self.doc.node(id) else {
            return;
        };
        let NodeContent::Image(image) = &node.content else {
            return;
        };
        if image.vector.is_some() {
            self.set_notice(
                "Esta capa ya es vectorial; el SVG no necesita upscale.",
                NoticeTone::Info,
            );
            cx.notify();
            return;
        }
        let source_id = image.asset.clone();
        let source_name = node.name.clone();
        let Some(source) = self.assets.get(&source_id).cloned() else {
            self.set_notice(
                "No se encontró el asset original de la imagen.",
                NoticeTone::Error,
            );
            cx.notify();
            return;
        };
        if !models::is_installed(&models::REALESRGAN) {
            self.set_notice(
                "Real-ESRGAN no está instalado. Abre Ajustes → Modelos de IA.",
                NoticeTone::Error,
            );
            cx.notify();
            return;
        }
        let Some(model_path) = models::model_path(&models::REALESRGAN) else {
            self.set_notice("No se encontró la carpeta de modelos.", NoticeTone::Error);
            cx.notify();
            return;
        };
        if u64::from(source.width) * u64::from(source.height) * 16 > danva_ai::MAX_UPSCALE_PIXELS {
            self.set_notice(
                "La imagen es demasiado grande para upscale por IA. Restaura el original o usa una imagen más pequeña.",
                NoticeTone::Error,
            );
            cx.notify();
            return;
        }
        let scale = scale.clamp(2.0, 4.0);

        let progress = Arc::new(AtomicU32::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let job_progress = progress.clone();
        let job_done = done.clone();
        let job_result = result.clone();
        let source_path = source.path.clone();
        std::thread::spawn(move || {
            let output = danva_ai::upscale(&model_path, &source_path, scale, move |value| {
                job_progress.store((value * 1000.0).round() as u32, Ordering::Relaxed);
            })
            .map_err(|error| format!("Real-ESRGAN falló: {error:#}"));
            if let Ok(mut slot) = job_result.lock() {
                *slot = Some(output);
            }
            job_done.store(true, Ordering::SeqCst);
        });

        self.upscale_job = Some(UpscaleJob {
            node_id: id,
            source_id,
            source_name,
            scale,
            progress,
            done,
            result,
        });
        self.set_notice(
            format!("Subiendo resolución ×{scale:.0} con Real-ESRGAN…"),
            NoticeTone::Info,
        );
        cx.notify();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let finished = this
                    .update(cx, |editor, cx| {
                        let finished = editor.poll_upscale_job();
                        cx.notify();
                        finished
                    })
                    .unwrap_or(true);
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_upscale_job(&mut self) -> bool {
        let Some(job) = &self.upscale_job else {
            return true;
        };
        if !job.done.load(Ordering::SeqCst) {
            return false;
        }

        let result = job.result.lock().ok().and_then(|mut slot| slot.take());
        let node_id = job.node_id;
        let source_id = job.source_id.clone();
        let source_name = job.source_name.clone();
        let scale = job.scale;
        self.upscale_job = None;

        let Some(result) = result else {
            self.set_notice("Real-ESRGAN no devolvió resultado.", NoticeTone::Error);
            return true;
        };
        let rgba = match result {
            Ok(rgba) => rgba,
            Err(error) => {
                self.set_notice(error, NoticeTone::Error);
                return true;
            }
        };
        let output_width = rgba.width();
        let output_height = rgba.height();

        let still_target = self
            .doc
            .node(node_id)
            .is_some_and(|node| match &node.content {
                NodeContent::Image(image) => image.asset == source_id,
                _ => false,
            });
        if !still_target {
            self.set_notice(
                "La imagen cambió; el upscale se descartó.",
                NoticeTone::Info,
            );
            return true;
        }

        match self
            .assets
            .insert_rgba(format!("{source_name} ({}×)", scale as u32), rgba)
        {
            Ok(upscaled) => {
                let before = self.doc.clone();
                let mut changed = false;
                if let Some(node) = self.doc.node_mut(node_id)
                    && let NodeContent::Image(image) = &mut node.content
                {
                    let original = image.original.clone().unwrap_or_else(|| source_id.clone());
                    image.original = Some(original);
                    image.asset = upscaled.id.clone();
                    image.mask = None;
                    image.vector = None;
                    changed = true;
                }
                if changed {
                    self.history.record(before);
                    self.set_notice(
                        format!(
                            "Upscale ×{} listo · {} × {} px",
                            scale as u32, output_width, output_height
                        ),
                        NoticeTone::Success,
                    );
                }
            }
            Err(error) => self.set_notice(error, NoticeTone::Error),
        }
        true
    }

    fn run_pipeline(&mut self, cx: &mut Context<Self>) {
        if self.background_job.is_some()
            || self.vector_job.is_some()
            || self.upscale_job.is_some()
            || self.pipeline_job.is_some()
        {
            self.set_notice("Ya hay un trabajo de IA en curso.", NoticeTone::Error);
            cx.notify();
            return;
        }
        let Some(id) = self.selection else {
            return;
        };
        let Some(node) = self.doc.node(id) else {
            return;
        };
        let NodeContent::Image(image) = &node.content else {
            return;
        };
        if image.vector.is_some() {
            self.set_notice(
                "Esta capa ya está vectorizada. Restaura el original para repetir el flujo.",
                NoticeTone::Info,
            );
            cx.notify();
            return;
        }
        let source_id = image.asset.clone();
        let source_name = node.name.clone();
        let source_rect = node.rect;
        let Some(source) = self.assets.get(&source_id).cloned() else {
            self.set_notice("No se encontró el asset de la imagen.", NoticeTone::Error);
            cx.notify();
            return;
        };
        if !models::is_installed(&models::U2NET) || !models::is_installed(&models::REALESRGAN) {
            self.set_notice(
                "El flujo completo necesita U2-Net y Real-ESRGAN. Descárgalos en Ajustes → Modelos de IA.",
                NoticeTone::Error,
            );
            cx.notify();
            return;
        }
        let (Some(u2net_path), Some(upscaler_path)) = (
            models::model_path(&models::U2NET),
            models::model_path(&models::REALESRGAN),
        ) else {
            self.set_notice("No se encontró la carpeta de modelos.", NoticeTone::Error);
            cx.notify();
            return;
        };
        if u64::from(source.width) * u64::from(source.height) * 16 > danva_ai::MAX_UPSCALE_PIXELS {
            self.set_notice(
                "La imagen es demasiado grande para el flujo completo.",
                NoticeTone::Error,
            );
            cx.notify();
            return;
        }
        let suggested_scale =
            ((source_rect.width * 300.0 / self.doc.dpi) / source.width as f32).clamp(1.0, 4.0);
        let scale = if suggested_scale > 2.0 { 4.0 } else { 2.0 };

        let stage = Arc::new(AtomicU8::new(0));
        let progress = Arc::new(AtomicU32::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let job_stage = stage.clone();
        let job_progress = progress.clone();
        let job_done = done.clone();
        let job_result = result.clone();
        let source_path = source.path.clone();
        std::thread::spawn(move || {
            let outcome: Result<PipelineOutput, String> = (|| {
                job_stage.store(0, Ordering::SeqCst);
                let upscaled = danva_ai::upscale(&upscaler_path, &source_path, scale, |value| {
                    job_progress.store((value * 1000.0).round() as u32, Ordering::Relaxed);
                })
                .map_err(|error| format!("Upscale: {error:#}"))?;

                job_stage.store(1, Ordering::SeqCst);
                job_progress.store(0, Ordering::Relaxed);
                let cutout = danva_ai::remove_background_rgba(&u2net_path, upscaled)
                    .map_err(|error| format!("Fondo: {error:#}"))?;

                job_stage.store(2, Ordering::SeqCst);
                job_progress.store(0, Ordering::Relaxed);
                let vector = danva_ai::vectorize_rgba(cutout.clone())
                    .map_err(|error| format!("Vector: {error:#}"))?;

                Ok(PipelineOutput { cutout, vector })
            })();
            if let Ok(mut slot) = job_result.lock() {
                *slot = Some(outcome);
            }
            job_done.store(true, Ordering::SeqCst);
        });

        self.pipeline_job = Some(PipelineJob {
            node_id: id,
            source_id,
            source_name,
            scale,
            stage,
            progress,
            done,
            result,
        });
        self.set_notice("Flujo completo: upscale → fondo → SVG…", NoticeTone::Info);
        cx.notify();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let finished = this
                    .update(cx, |editor, cx| {
                        let finished = editor.poll_pipeline_job(cx);
                        cx.notify();
                        finished
                    })
                    .unwrap_or(true);
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_pipeline_job(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(job) = &self.pipeline_job else {
            return true;
        };
        if !job.done.load(Ordering::SeqCst) {
            return false;
        }

        let result = job.result.lock().ok().and_then(|mut slot| slot.take());
        let node_id = job.node_id;
        let source_id = job.source_id.clone();
        let source_name = job.source_name.clone();
        let scale = job.scale;
        self.pipeline_job = None;

        let Some(result) = result else {
            self.set_notice(
                "El flujo completo no devolvió resultado.",
                NoticeTone::Error,
            );
            return true;
        };
        let output = match result {
            Ok(output) => output,
            Err(error) => {
                self.set_notice(error, NoticeTone::Error);
                return true;
            }
        };

        let still_target = self
            .doc
            .node(node_id)
            .is_some_and(|node| match &node.content {
                NodeContent::Image(image) => image.asset == source_id,
                _ => false,
            });
        if !still_target {
            self.set_notice(
                "La imagen cambió; el flujo completo se descartó.",
                NoticeTone::Info,
            );
            return true;
        }

        let vector_width = output.vector.width;
        let vector_height = output.vector.height;
        let (preview, preview_label, warning) =
            match self.rasterize_svg(cx, &output.vector.svg, vector_width, vector_height) {
                Ok(preview) => (preview, "(vector)", None),
                Err(error) => (output.cutout, "(sin fondo)", Some(error)),
            };
        let vector_asset =
            match self
                .assets
                .insert_svg(output.vector.svg, vector_width, vector_height)
            {
                Ok(asset) => asset,
                Err(error) => {
                    self.set_notice(error, NoticeTone::Error);
                    return true;
                }
            };
        let preview_asset = match self
            .assets
            .insert_rgba(format!("{source_name} {preview_label}"), preview)
        {
            Ok(asset) => asset,
            Err(error) => {
                self.set_notice(error, NoticeTone::Error);
                return true;
            }
        };

        let before = self.doc.clone();
        let mut changed = false;
        if let Some(node) = self.doc.node_mut(node_id)
            && let NodeContent::Image(image) = &mut node.content
        {
            let original = image.original.clone().unwrap_or_else(|| source_id.clone());
            image.original = Some(original);
            image.asset = preview_asset.id.clone();
            image.mask = None;
            image.vector = Some(vector_asset.id.clone());
            changed = true;
        }
        if changed {
            self.history.record(before);
            let had_warning = warning.is_some();
            let message = if let Some(warning) = warning {
                format!("Flujo completo listo, pero la vista SVG falló: {warning}")
            } else {
                format!("Flujo completo listo · ×{} · fondo · SVG", scale as u32)
            };
            self.set_notice(
                message,
                if had_warning {
                    NoticeTone::Info
                } else {
                    NoticeTone::Success
                },
            );
        }
        true
    }

    fn rasterize_svg(
        &self,
        cx: &mut Context<Self>,
        svg: &str,
        width: u32,
        height: u32,
    ) -> Result<image::RgbaImage, String> {
        let max_dimension = width.max(height) as f32;
        // Keep the raster preview crisp while zooming: up to 4x native, but
        // never larger than 4096 px on the longest side.
        let scale = (4096.0 / max_dimension).clamp(1.0, 4.0);
        let target_width = ((width as f32 * scale).round() as u32).max(1);
        let target_height = ((height as f32 * scale).round() as u32).max(1);

        let renderer = cx.svg_renderer();
        let parsed = renderer
            .parse_svg(svg.as_bytes())
            .map_err(|error| format!("El SVG generado no es válido: {error}"))?;
        let render = renderer
            .render_parsed(
                &parsed,
                SvgSize::ExactSize(size(
                    DevicePixels(target_width as i32),
                    DevicePixels(target_height as i32),
                )),
            )
            .map_err(|error| format!("No se pudo rasterizar el SVG: {error}"))?;
        let bytes = render
            .as_bytes(0)
            .ok_or_else(|| "El SVG no produjo una imagen".to_string())?;
        let expected = target_width as usize * target_height as usize * 4;
        if bytes.len() != expected {
            return Err("El SVG se rasterizó con un tamaño inesperado".to_string());
        }
        let mut rgba = image::RgbaImage::new(target_width, target_height);
        for (index, pixel) in rgba.pixels_mut().enumerate() {
            let source = &bytes[index * 4..index * 4 + 4];
            // gpui renders SVG to straight BGRA.
            pixel.0 = [source[2], source[1], source[0], source[3]];
        }
        Ok(rgba)
    }

    fn save_vector_svg(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selection else {
            return;
        };
        let Some(node) = self.doc.node(id) else {
            return;
        };
        let NodeContent::Image(image) = &node.content else {
            return;
        };
        let Some(vector_id) = image.vector.clone() else {
            return;
        };
        let file_name = svg_file_name(&node.name);
        let Some(vector) = self.assets.get_vector(&vector_id).cloned() else {
            self.set_notice("No se encontró el SVG de esta imagen.", NoticeTone::Error);
            cx.notify();
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .set_title("Guardar SVG")
            .add_filter("SVG", &["svg"])
            .set_file_name(&file_name)
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, &vector.svg) {
            Ok(()) => self.set_notice(
                format!("SVG guardado en {}", path.display()),
                NoticeTone::Success,
            ),
            Err(error) => self.set_notice(
                format!("No se pudo guardar el SVG: {error}"),
                NoticeTone::Error,
            ),
        }
        cx.notify();
    }

    fn restore_image_original(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selection else {
            return;
        };
        let before = self.doc.clone();
        let mut changed = false;
        if let Some(node) = self.doc.node_mut(id)
            && let NodeContent::Image(image) = &mut node.content
            && let Some(original) = image.original.take()
        {
            image.asset = original;
            image.mask = None;
            image.vector = None;
            changed = true;
        }
        if changed {
            self.history.record(before);
            self.set_notice("Original restaurado", NoticeTone::Success);
            cx.notify();
        }
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = true;
        self.clear_notice();
        cx.notify();
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        cx.notify();
    }

    fn download_u2net(&mut self, cx: &mut Context<Self>) {
        self.start_model_download_for(&models::U2NET, cx);
    }

    fn download_realesrgan(&mut self, cx: &mut Context<Self>) {
        self.start_model_download_for(&models::REALESRGAN, cx);
    }

    fn start_model_download_for(
        &mut self,
        model: &'static models::ModelInfo,
        cx: &mut Context<Self>,
    ) {
        if self.download.is_some() || models::is_installed(model) {
            return;
        }
        let received = Arc::new(AtomicU64::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let progress = received.clone();
        let finished = done.clone();
        let failure = error.clone();
        std::thread::spawn(move || {
            let result = models::download_model(model, move |bytes| {
                progress.store(bytes, Ordering::Relaxed);
            });
            if let Err(error) = result
                && let Ok(mut slot) = failure.lock()
            {
                *slot = Some(error);
            }
            finished.store(true, Ordering::SeqCst);
        });
        self.download = Some(DownloadState {
            model,
            received,
            total: model.size,
            done,
            error,
        });
        self.clear_notice();
        cx.notify();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let finished = this
                    .update(cx, |editor, cx| {
                        let done = editor.poll_model_download();
                        cx.notify();
                        done
                    })
                    .unwrap_or(true);
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_model_download(&mut self) -> bool {
        let Some(download) = &self.download else {
            return true;
        };
        if !download.done.load(Ordering::SeqCst) {
            return false;
        }
        let error = download
            .error
            .lock()
            .ok()
            .and_then(|mut error| error.take());
        let tone = if error.is_some() {
            NoticeTone::Error
        } else {
            NoticeTone::Success
        };
        let message = error.unwrap_or_else(|| format!("{} instalado", download.model.name));
        self.set_notice(message, tone);
        self.download = None;
        true
    }

    fn delete_background_model(&mut self, cx: &mut Context<Self>) {
        self.delete_model(&models::U2NET, cx);
    }

    fn delete_upscaler_model(&mut self, cx: &mut Context<Self>) {
        self.delete_model(&models::REALESRGAN, cx);
    }

    fn delete_model(&mut self, model: &'static models::ModelInfo, cx: &mut Context<Self>) {
        if self.download.is_some() {
            self.set_notice("Espera a que termine la descarga.", NoticeTone::Error);
            cx.notify();
            return;
        }
        let Some(path) = models::model_path(model) else {
            return;
        };
        match std::fs::remove_file(&path) {
            Ok(()) => self.set_notice(
                format!("Modelo {} eliminado", model.name),
                NoticeTone::Success,
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.set_notice("El modelo ya no estaba instalado", NoticeTone::Info);
            }
            Err(error) => {
                self.set_notice(
                    format!("No se pudo eliminar el modelo: {error}"),
                    NoticeTone::Error,
                );
            }
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn model_card_view(
        &self,
        model: &'static models::ModelInfo,
        description: &'static str,
        download_label: &'static str,
        download_id: &'static str,
        download_action: fn(&mut Self, &mut Context<Self>),
        delete_id: &'static str,
        delete_action: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Div {
        let installed = models::is_installed(model);
        let download = self
            .download
            .as_ref()
            .filter(|download| download.model.file_name == model.file_name);
        let (status, color) = if installed {
            ("Instalado", theme::OK)
        } else if download.is_some() {
            ("Descargando", theme::ACCENT)
        } else {
            ("No instalado", theme::DIM)
        };

        let mut card = div()
            .p_4()
            .rounded_lg()
            .bg(rgb(theme::PANEL_ALT))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(model.name),
                            )
                            .child(div().text_xs().text_color(rgb(theme::MUTED)).child(format!(
                                "{} · {} · {}",
                                model.task,
                                format_size(model.size),
                                model.license
                            ))),
                    )
                    .child(div().text_xs().text_color(rgb(color)).child(status)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(description),
            );

        if let Some(download) = download {
            let received = download.received.load(Ordering::Relaxed);
            let fraction = (received as f32 / download.total as f32).clamp(0.0, 1.0);
            card = card
                .child(div().text_xs().text_color(rgb(theme::MUTED)).child(format!(
                    "Descargando… {:.0} MB / {:.0} MB",
                    received as f64 / 1_048_576.0,
                    download.total as f64 / 1_048_576.0
                )))
                .child(
                    div()
                        .w(px(420.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(rgb(theme::PANEL_HOVER))
                        .child(
                            div()
                                .w(px(420.0 * fraction))
                                .h_full()
                                .rounded_full()
                                .bg(rgb(theme::ACCENT)),
                        ),
                );
        } else if installed {
            card = card.child(div().flex().gap_2().child(self.action_button(
                delete_id,
                "Eliminar modelo",
                true,
                cx,
                delete_action,
            )));
        } else {
            card = card.child(div().flex().gap_2().child(self.action_button(
                download_id,
                download_label,
                false,
                cx,
                download_action,
            )));
        }

        card.child(
            div()
                .text_xs()
                .text_color(rgb(theme::DIM))
                .child("SHA-256 verificado · descarga opcional"),
        )
    }

    fn settings_view(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let u2net = self.model_card_view(
            &models::U2NET,
            "Segmentación local de un solo objeto. El recorte conserva transparencia.",
            "Descargar U2-Net (176 MB)",
            "download-u2net",
            Self::download_u2net,
            "delete-u2net",
            Self::delete_background_model,
            cx,
        );
        let upscaler = self.model_card_view(
            &models::REALESRGAN,
            "Superresolución 4× por mosaicos para fotos y arte raster. Usa DirectML con GPU y cae a CPU si hace falta.",
            "Descargar Real-ESRGAN (34 MB)",
            "download-realesrgan",
            Self::download_realesrgan,
            "delete-realesrgan",
            Self::delete_upscaler_model,
            cx,
        );

        let mut panel = div()
            .w(px(720.0))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Modelos de IA"),
            )
            .child(div().text_xs().text_color(rgb(theme::MUTED)).child(
                "La inferencia es 100% local. La única conexión es la descarga del modelo; \
                 después Danva funciona sin internet.",
            ))
            .child(u2net)
            .child(upscaler)
            .child(
                div()
                    .p_4()
                    .rounded_lg()
                    .bg(rgb(theme::PANEL_ALT))
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Vectorización · VTracer"),
                    )
                    .child(div().text_xs().text_color(rgb(theme::MUTED)).child(
                        "Disponible sin modelo: convierte logos e ilustraciones planas en SVG.",
                    )),
            );

        if let Some(notice) = &self.notice {
            panel = panel.child(
                div()
                    .text_xs()
                    .text_color(rgb(self.notice_tone.color()))
                    .child(notice.clone()),
            );
        }

        div()
            .id("settings-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
            .text_sm()
            .child(
                div()
                    .flex_none()
                    .h(px(theme::TOPBAR_H))
                    .w_full()
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .bg(rgb(theme::PANEL))
                    .child(div().text_sm().font_weight(FontWeight::BOLD).child("Danva"))
                    .child(div().w(px(1.0)).h(px(22.0)).bg(rgb(theme::BORDER)))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Ajustes"),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("settings-back")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(theme::PANEL_ALT))
                            .border_1()
                            .border_color(rgb(theme::BORDER))
                            .text_xs()
                            .text_color(rgb(theme::TEXT))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme::PANEL_HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx)))
                            .child("← Volver"),
                    ),
            )
            .child(hdivider())
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .justify_center()
                    .py_6()
                    .child(panel),
            )
    }

    fn image_info(&self, image: &danva_core::ImageContent, rect: Rect) -> Div {
        let Some(asset) = self.assets.get(&image.asset) else {
            return div()
                .p_3()
                .rounded_lg()
                .bg(rgb(theme::PANEL_ALT))
                .border_1()
                .border_color(rgb(theme::DANGER))
                .text_xs()
                .text_color(rgb(theme::DANGER))
                .child("No se encontró el asset de esta imagen.");
        };

        let vector = image
            .vector
            .as_ref()
            .and_then(|id| self.assets.get_vector(id));
        let native_width = vector.map_or(asset.width, |vector| vector.width);
        let native_height = vector.map_or(asset.height, |vector| vector.height);
        let effective_dpi = effective_dpi(native_width, self.doc.dpi, rect.width);
        let dpi_color = if effective_dpi >= 300.0 {
            theme::OK
        } else if effective_dpi >= 200.0 {
            theme::WARN
        } else {
            theme::DANGER
        };
        let file_size = asset.byte_len as f64 / 1_048_576.0;

        let mut card = div()
            .p_3()
            .rounded_lg()
            .bg(rgb(theme::PANEL_ALT))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::MUTED))
                    .child("IMAGEN"),
            )
            .child(info_row(
                "Nativa",
                format!("{native_width} × {native_height} px"),
                theme::TEXT,
            ))
            .child(info_row(
                "DPI efectivo",
                format!("{effective_dpi:.0} dpi"),
                dpi_color,
            ))
            .child(info_row(
                "Archivo",
                format!("{} · {file_size:.1} MB", asset.name),
                theme::MUTED,
            ));

        if let Some(vector) = vector {
            card = card.child(info_row(
                "Vectorial",
                format!("SVG · {:.0} KB", vector.svg.len() as f64 / 1024.0),
                theme::OK,
            ));
        }

        if effective_dpi < 200.0 {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::DANGER))
                    .child("Resolución baja para impresión. Usa una imagen más grande o espera al upscale por IA."),
            );
        } else if effective_dpi < 300.0 {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::WARN))
                    .child("Por debajo de 300 dpi. Revisa el tamaño final antes de imprimir."),
            );
        }

        card.child(div().h(px(1.0)).w_full().bg(rgb(theme::BORDER)))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::DIM))
                    .child("Esquinas: proporción bloqueada · Shift: libre"),
            )
            .child(
                div().text_xs().text_color(rgb(theme::DIM)).child(
                    "Quitar fondo y vectorización disponibles · Upscale en la próxima fase.",
                ),
            )
    }

    fn inspector_empty(&self) -> Div {
        let preset = PRESETS[self.preset_index];
        let has_print_guides = self.doc.bleed_mm > 0.0 || self.doc.safe_mm > 0.0;

        let mut panel = div().px_3().pb_4().flex().flex_col().gap_3();
        panel = panel.child(
            div()
                .p_3()
                .rounded_lg()
                .bg(rgb(theme::PANEL_ALT))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Todo empieza con una imagen o una forma"),
                )
                .child(div().text_xs().text_color(rgb(theme::MUTED)).child(
                    "Arrastra una foto a la ventana, usa I, o elige R/O para dibujar. \
                             Luego ajusta tamaño, posición y capas desde aquí.",
                ))
                .child(div().h(px(1.0)).w_full().bg(rgb(theme::BORDER)))
                .child(shortcut_row("I", "Importar imagen"))
                .child(shortcut_row("V", "Seleccionar y mover"))
                .child(shortcut_row("R", "Dibujar rectángulo"))
                .child(shortcut_row("O", "Dibujar elipse"))
                .child(shortcut_row("Espacio", "Mover el lienzo")),
        );

        panel = panel.child(
            div()
                .p_3()
                .rounded_lg()
                .bg(rgb(theme::PANEL_ALT))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::MUTED))
                        .child(if preset.is_print() {
                            "MODO IMPRESIÓN"
                        } else {
                            "MODO DIGITAL"
                        }),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{} · {:.0} dpi", preset.label, self.doc.dpi)),
                )
                .when(has_print_guides, |card| {
                    card.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(dot(theme::BLEED))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("Sangrado {:.0} mm", self.doc.bleed_mm)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(dot(theme::SAFE))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format!("Área segura {:.0} mm", self.doc.safe_mm)),
                            ),
                    )
                })
                .when(!has_print_guides, |card| {
                    card.child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child("Alta resolución para redes y productos digitales."),
                    )
                }),
        );

        panel
    }

    fn canvas_view(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let draft = match &self.drag {
            DragState::Create {
                start,
                current,
                kind,
                ..
            } => Some(DraftShape {
                rect: Rect::from_points(*start, *current),
                kind: *kind,
            }),
            _ => None,
        };

        let images: HashMap<AssetId, Arc<RenderImage>> = self
            .doc
            .nodes
            .iter()
            .filter_map(|node| match &node.content {
                NodeContent::Image(image) => self
                    .assets
                    .render(&image.asset)
                    .map(|render| (image.asset.clone(), render)),
                NodeContent::Shape { .. } => None,
            })
            .collect();

        let snapshot = CanvasSnapshot {
            doc: self.doc.clone(),
            images,
            selection: self.selection,
            hover_node: self.hover_node,
            hover_handle: self.hover_handle,
            draft,
            guides: self.guides.clone(),
            show_print_guides: self.show_print_guides,
        };

        let prepaint_viewport = self.viewport.clone();
        let paint_viewport = self.viewport.clone();
        let auto_fit = self.auto_fit.clone();
        let canvas_bounds = self.canvas_bounds.clone();
        let doc_width = self.doc.width;
        let doc_height = self.doc.height;
        let cursor = self.cursor_style();

        let canvas = canvas(
            move |bounds, _window, _cx| {
                canvas_bounds.set(Some(bounds));
                if auto_fit.get() {
                    prepaint_viewport.set(Viewport::fit(bounds, doc_width, doc_height));
                }
            },
            move |bounds, _, window, _cx| {
                canvas::paint(&snapshot, bounds, paint_viewport.get(), window);
            },
        )
        .size_full();

        div()
            .id("canvas-wrap")
            .flex_1()
            .h_full()
            .bg(rgb(theme::WORKSPACE))
            .overflow_hidden()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::handle_scroll))
            .child(canvas)
    }

    fn status_bar(&self, window: &Window) -> Div {
        let zoom = self.viewport_for_display(window).zoom;
        let preset = PRESETS[self.preset_index];
        let (mm_width, mm_height) = self.doc.physical_size_mm();
        let size_label = if preset.is_print() {
            format!("{mm_width:.0} × {mm_height:.0} mm")
        } else {
            format!("{:.0} × {:.0} px", self.doc.width, self.doc.height)
        };
        let selection_label = self
            .selection
            .and_then(|id| self.doc.node(id))
            .map(|node| node.name.clone())
            .unwrap_or_else(|| "Sin selección".to_string());
        let hint = self
            .notice
            .clone()
            .unwrap_or_else(|| theme::HINT.to_string());
        let hint_color = if self.notice.is_some() {
            self.notice_tone.color()
        } else {
            theme::MUTED
        };

        div()
            .flex_none()
            .h(px(theme::STATUS_H))
            .w_full()
            .px_4()
            .flex()
            .items_center()
            .gap_3()
            .overflow_hidden()
            .bg(rgb(theme::PANEL))
            .text_xs()
            .text_color(rgb(theme::MUTED))
            .child(format!("{:.0}%", zoom * 100.0))
            .child("·")
            .child(format!(
                "{} · {} dpi · {}",
                preset.label, self.doc.dpi, size_label
            ))
            .child(div().flex_1())
            .child(format!(
                "X {:.0} · Y {:.0}",
                self.cursor_doc.x, self.cursor_doc.y
            ))
            .child("·")
            .child(div().text_color(rgb(theme::TEXT)).child(selection_label))
            .child(div().w(px(1.0)).h(px(12.0)).bg(rgb(theme::BORDER)))
            .child(
                div()
                    .max_w(px(760.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(rgb(hint_color))
                    .child(hint),
            )
    }

    fn icon_button(
        &self,
        id: &'static str,
        label: &'static str,
        button_size: f32,
        enabled: bool,
        cx: &mut Context<Self>,
        action: fn(&mut Self, &mut Context<Self>),
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(button_size))
            .flex()
            .justify_center()
            .items_center()
            .rounded_md()
            .text_base()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if enabled {
                rgb(theme::TEXT)
            } else {
                rgb(theme::DIM)
            })
            .when(enabled, |button| {
                button
                    .hover(|style| style.bg(rgb(theme::PANEL_HOVER)))
                    .cursor_pointer()
            })
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .child(label)
    }

    fn mini_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        action: fn(&mut Self, &mut Context<Self>),
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(24.0))
            .flex()
            .justify_center()
            .items_center()
            .rounded_md()
            .bg(rgb(theme::PANEL_ALT))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .text_xs()
            .text_color(rgb(theme::TEXT))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::PANEL_HOVER)))
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .child(label)
    }

    fn action_button(
        &self,
        id: &'static str,
        label: &'static str,
        danger: bool,
        cx: &mut Context<Self>,
        action: fn(&mut Self, &mut Context<Self>),
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex_1()
            .h(px(34.0))
            .flex()
            .justify_center()
            .items_center()
            .rounded_md()
            .bg(rgb(theme::PANEL_ALT))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .text_xs()
            .text_color(if danger {
                rgb(theme::DANGER)
            } else {
                rgb(theme::TEXT)
            })
            .cursor_pointer()
            .hover(move |style| {
                if danger {
                    style.bg(rgb(0x2A151A))
                } else {
                    style.bg(rgb(theme::PANEL_HOVER))
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .child(label)
    }

    fn cursor_style(&self) -> CursorStyle {
        match &self.drag {
            DragState::Pan { .. } => CursorStyle::ClosedHand,
            DragState::Create { .. } => CursorStyle::Crosshair,
            DragState::Move { .. } => CursorStyle::ClosedHand,
            DragState::Resize { handle, .. } => canvas::cursor_for_handle(*handle),
            DragState::None => {
                if self.space_down || self.tool == Tool::Hand {
                    CursorStyle::OpenHand
                } else if matches!(self.tool, Tool::Rectangle | Tool::Ellipse) {
                    CursorStyle::Crosshair
                } else if let Some(handle) = self.hover_handle {
                    canvas::cursor_for_handle(handle)
                } else if self.hover_node.is_some() {
                    CursorStyle::PointingHand
                } else {
                    CursorStyle::Arrow
                }
            }
        }
    }

    /// The viewport the user should see. While auto-fit is on, derive it from
    /// the window's current content size. Reading only the last painted canvas
    /// bounds would make the zoom label lag one frame behind after maximizing.
    fn viewport_for_display(&self, window: &Window) -> Viewport {
        if self.auto_fit.get() {
            let window_size = window.viewport_size();
            let canvas_width =
                (window_size.width.as_f32() - theme::RAIL_W - theme::LEFT_W - theme::RIGHT_W - 3.0)
                    .max(1.0);
            let canvas_height =
                (window_size.height.as_f32() - theme::TOPBAR_H - theme::STATUS_H - 2.0).max(1.0);
            Viewport::fit(
                Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(canvas_width), px(canvas_height)),
                ),
                self.doc.width,
                self.doc.height,
            )
        } else {
            self.viewport.get()
        }
    }

    fn canvas_origin(&self) -> Option<Point<Pixels>> {
        self.canvas_bounds.get().map(|bounds| bounds.origin)
    }

    fn screen_to_doc(&self, screen: Point<Pixels>) -> DocPoint {
        let Some(bounds) = self.canvas_bounds.get() else {
            return DocPoint::default();
        };
        self.viewport.get().screen_to_doc(screen, bounds.origin)
    }

    fn snap_threshold(&self) -> f32 {
        (SNAP_SCREEN_PX / self.viewport.get().zoom).clamp(0.5, 64.0)
    }

    fn refresh_hover(&mut self, screen: Point<Pixels>) {
        if self.tool != Tool::Select {
            self.hover_node = None;
            self.hover_handle = None;
            return;
        }
        let Some(origin) = self.canvas_origin() else {
            self.hover_node = None;
            self.hover_handle = None;
            return;
        };
        let viewport = self.viewport.get();
        self.hover_handle = self
            .selection
            .and_then(|id| self.doc.node(id))
            .and_then(|node| canvas::hit_handle(node.rect, screen, viewport, origin));
        self.hover_node = if self.hover_handle.is_none() {
            let point = viewport.screen_to_doc(screen, origin);
            self.doc.topmost_at(point)
        } else {
            None
        };
    }

    fn set_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_active() {
            self.cancel_drag(cx);
        }
        self.tool = tool;
        self.drag = DragState::None;
        self.guides.clear();
        self.hover_handle = None;
        self.hover_node = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn apply_preset(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preset) = PRESETS.get(index).copied() else {
            return;
        };
        if self.preset_index == index {
            self.auto_fit.set(true);
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }

        let before = self.doc.clone();
        self.doc.apply_preset(&preset);
        self.history.record(before);
        self.preset_index = index;
        self.show_print_guides = preset.is_print();
        self.auto_fit.set(true);
        self.drag = DragState::None;
        self.guides.clear();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn select_node(&mut self, id: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        self.selection = Some(id);
        self.hover_node = Some(id);
        self.hover_handle = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn toggle_visibility(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let before = self.doc.clone();
        let Some(node) = self.doc.node_mut(id) else {
            return;
        };
        node.visible = !node.visible;
        self.history.record(before);
        cx.notify();
    }

    fn toggle_print_guides(&mut self, cx: &mut Context<Self>) {
        self.show_print_guides = !self.show_print_guides;
        cx.notify();
    }

    fn set_fill(&mut self, color: Rgba8, cx: &mut Context<Self>) {
        let Some(id) = self.selection else {
            return;
        };
        let Some(node) = self.doc.node(id) else {
            return;
        };
        if node.shape_kind().is_none() || node.fill() == Some(color) {
            return;
        }
        let before = self.doc.clone();
        if let Some(node) = self.doc.node_mut(id)
            && let NodeContent::Shape { fill, .. } = &mut node.content
        {
            *fill = color;
            self.history.record(before);
            cx.notify();
        }
    }

    fn adjust_radius(&mut self, delta: f32, cx: &mut Context<Self>) {
        let Some(id) = self.selection else {
            return;
        };
        let Some(node) = self.doc.node(id) else {
            return;
        };
        let Some(ShapeKind::Rectangle { corner_radius }) = node.shape_kind() else {
            return;
        };
        let maximum = node.rect.width.min(node.rect.height) / 2.0;
        let updated = (corner_radius + delta).clamp(0.0, maximum);
        if (updated - corner_radius).abs() < 0.001 {
            return;
        }
        let before = self.doc.clone();
        if let Some(node) = self.doc.node_mut(id)
            && let NodeContent::Shape { kind, .. } = &mut node.content
        {
            *kind = ShapeKind::Rectangle {
                corner_radius: updated,
            };
        }
        self.history.record(before);
        cx.notify();
    }

    fn radius_down(&mut self, cx: &mut Context<Self>) {
        self.adjust_radius(-16.0, cx);
    }

    fn radius_up(&mut self, cx: &mut Context<Self>) {
        self.adjust_radius(16.0, cx);
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if self.history.undo(&mut self.doc) {
            if let Some(id) = self.selection
                && self.doc.node(id).is_none()
            {
                self.selection = None;
            }
            self.sync_preset_index();
            self.hover_node = None;
            self.hover_handle = None;
            cx.notify();
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if self.history.redo(&mut self.doc) {
            if let Some(id) = self.selection
                && self.doc.node(id).is_none()
            {
                self.selection = None;
            }
            self.sync_preset_index();
            self.hover_node = None;
            self.hover_handle = None;
            cx.notify();
        }
    }

    fn sync_preset_index(&mut self) {
        let previous = self.preset_index;
        if let Some(index) = PRESETS.iter().position(|preset| {
            (preset.width - self.doc.width).abs() < 0.5
                && (preset.height - self.doc.height).abs() < 0.5
                && (preset.dpi - self.doc.dpi).abs() < 0.5
        }) {
            self.preset_index = index;
            if previous != index {
                self.show_print_guides = PRESETS[index].is_print();
            }
        }
    }

    fn delete_selection(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selection else {
            return;
        };
        let before = self.doc.clone();
        if self.doc.remove_node(id).is_some() {
            self.selection = None;
            self.hover_node = None;
            self.hover_handle = None;
            self.history.record(before);
            cx.notify();
        }
    }

    fn duplicate_selection(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selection else {
            return;
        };
        let before = self.doc.clone();
        if let Some(copy) = self.doc.duplicate_node(id) {
            self.selection = Some(copy);
            self.hover_node = Some(copy);
            self.history.record(before);
            cx.notify();
        }
    }

    fn bring_forward(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selection else {
            return;
        };
        let before = self.doc.clone();
        if self.doc.bring_forward(id) {
            self.history.record(before);
            cx.notify();
        }
    }

    fn send_backward(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selection else {
            return;
        };
        let before = self.doc.clone();
        if self.doc.send_backward(id) {
            self.history.record(before);
            cx.notify();
        }
    }

    fn zoom_in(&mut self, cx: &mut Context<Self>) {
        let zoom = self.viewport.get().zoom;
        self.set_zoom(zoom * 1.2, cx);
    }

    fn zoom_out(&mut self, cx: &mut Context<Self>) {
        let zoom = self.viewport.get().zoom;
        self.set_zoom(zoom / 1.2, cx);
    }

    fn fit_view(&mut self, cx: &mut Context<Self>) {
        self.auto_fit.set(true);
        cx.notify();
    }

    fn actual_size(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(1.0, cx);
    }

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let Some(bounds) = self.canvas_bounds.get() else {
            self.viewport.set(Viewport {
                zoom,
                pan: self.viewport.get().pan,
            });
            cx.notify();
            return;
        };
        let pan_x = (bounds.size.width.as_f32() - self.doc.width * zoom) / 2.0;
        let pan_y = (bounds.size.height.as_f32() - self.doc.height * zoom) / 2.0;
        self.viewport.set(Viewport {
            zoom,
            pan: point(px(pan_x), px(pan_y)),
        });
        self.auto_fit.set(false);
        cx.notify();
    }

    fn zoom_at(&mut self, screen: Point<Pixels>, factor: f32, cx: &mut Context<Self>) {
        let Some(bounds) = self.canvas_bounds.get() else {
            let zoom = self.viewport.get().zoom * factor;
            self.set_zoom(zoom, cx);
            return;
        };
        let old = self.viewport.get();
        let new_zoom = (old.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (new_zoom - old.zoom).abs() < f32::EPSILON {
            return;
        }
        let document_point = old.screen_to_doc(screen, bounds.origin);
        let pan_x = screen.x.as_f32() - bounds.origin.x.as_f32() - document_point.x * new_zoom;
        let pan_y = screen.y.as_f32() - bounds.origin.y.as_f32() - document_point.y * new_zoom;
        self.viewport.set(Viewport {
            zoom: new_zoom,
            pan: point(px(pan_x), px(pan_y)),
        });
        self.auto_fit.set(false);
        cx.notify();
    }

    fn nudge(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let Some(id) = self.selection else {
            return;
        };
        if self.doc.node(id).is_none() {
            return;
        }
        let before = self.doc.clone();
        if let Some(node) = self.doc.node_mut(id) {
            node.rect.x += dx;
            node.rect.y += dy;
        }
        self.history.record(before);
        cx.notify();
    }

    fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(before) = self.drag.before_document().cloned() {
            self.doc = before;
        }
        self.drag = DragState::None;
        self.guides.clear();
        self.hover_node = None;
        self.hover_handle = None;
        cx.notify();
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        let drag = std::mem::replace(&mut self.drag, DragState::None);
        self.guides.clear();

        match drag {
            DragState::Create {
                start,
                current,
                kind,
                before,
            } => {
                let mut rect = Rect::from_points(start, current);
                let zoom = self.viewport.get().zoom;
                if rect.width * zoom < 3.0 || rect.height * zoom < 3.0 {
                    let base = (self.doc.width.min(self.doc.height) * 0.22).clamp(80.0, 900.0);
                    let height = if matches!(kind, ShapeKind::Ellipse) {
                        base
                    } else {
                        base * 0.62
                    };
                    rect = Rect::new(start.x - base / 2.0, start.y - height / 2.0, base, height);
                }

                let id = match kind {
                    ShapeKind::Rectangle { .. } => self.doc.add_rect(rect, PALETTE[2]),
                    ShapeKind::Ellipse => self.doc.add_ellipse(rect, PALETTE[2]),
                };
                self.history.record(before);
                self.selection = Some(id);
                self.hover_node = None;
                self.hover_handle = None;
                self.tool = Tool::Select;
            }
            DragState::Move {
                node_id, before, ..
            }
            | DragState::Resize {
                node_id, before, ..
            } => {
                let changed = match (self.doc.node(node_id), before.node(node_id)) {
                    (Some(now), Some(then)) => !now.rect.approx_eq(then.rect),
                    _ => false,
                };
                if changed {
                    self.history.record(before);
                }
            }
            DragState::Pan { .. } | DragState::None => {}
        }

        cx.notify();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let Some(origin) = self.canvas_origin() else {
            return;
        };
        let screen = event.position;
        let point_in_doc = self.screen_to_doc(screen);
        self.cursor_doc = point_in_doc;

        if event.button != MouseButton::Left && event.button != MouseButton::Middle {
            return;
        }

        self.auto_fit.set(false);

        if event.button == MouseButton::Middle || self.space_down || self.tool == Tool::Hand {
            self.drag = DragState::Pan {
                start_mouse: screen,
                start_pan: self.viewport.get().pan,
            };
            self.guides.clear();
            cx.notify();
            return;
        }

        match self.tool {
            Tool::Rectangle | Tool::Ellipse => {
                let kind = if self.tool == Tool::Rectangle {
                    ShapeKind::Rectangle { corner_radius: 0.0 }
                } else {
                    ShapeKind::Ellipse
                };
                self.drag = DragState::Create {
                    start: point_in_doc,
                    current: point_in_doc,
                    kind,
                    before: self.doc.clone(),
                };
                self.selection = None;
                self.hover_node = None;
                self.hover_handle = None;
                self.guides.clear();
            }
            Tool::Select => {
                let handle_hit = self.selection.and_then(|id| {
                    self.doc.node(id).and_then(|node| {
                        let viewport = self.viewport.get();
                        canvas::hit_handle(node.rect, screen, viewport, origin)
                            .map(|handle| (id, node.rect, handle))
                    })
                });

                if let Some((id, original, handle)) = handle_hit {
                    self.drag = DragState::Resize {
                        node_id: id,
                        handle,
                        original,
                        before: self.doc.clone(),
                    };
                    self.guides.clear();
                    cx.notify();
                    return;
                }

                if let Some(id) = self.doc.topmost_at(point_in_doc) {
                    let original = self.doc.node(id).map(|node| node.rect);
                    self.selection = Some(id);
                    self.hover_node = Some(id);
                    self.hover_handle = None;
                    if let Some(original) = original {
                        self.drag = DragState::Move {
                            node_id: id,
                            start_mouse: point_in_doc,
                            original,
                            before: self.doc.clone(),
                        };
                    }
                } else {
                    self.selection = None;
                    self.hover_node = None;
                    self.hover_handle = None;
                    self.drag = DragState::None;
                }
                self.guides.clear();
            }
            Tool::Hand => {
                self.drag = DragState::Pan {
                    start_mouse: screen,
                    start_pan: self.viewport.get().pan,
                };
            }
        }

        cx.notify();
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let point_in_doc = self.screen_to_doc(event.position);
        self.cursor_doc = point_in_doc;

        if !self.drag.is_active() {
            self.refresh_hover(event.position);
            cx.notify();
            return;
        }

        let mut drag = std::mem::replace(&mut self.drag, DragState::None);
        match &mut drag {
            DragState::Pan {
                start_mouse,
                start_pan,
            } => {
                let dx = event.position.x.as_f32() - start_mouse.x.as_f32();
                let dy = event.position.y.as_f32() - start_mouse.y.as_f32();
                self.viewport.set(Viewport {
                    zoom: self.viewport.get().zoom,
                    pan: point(px(start_pan.x.as_f32() + dx), px(start_pan.y.as_f32() + dy)),
                });
                self.guides.clear();
            }
            DragState::Create { start, current, .. } => {
                let mut point = point_in_doc;
                if event.modifiers.shift {
                    let dx = point.x - start.x;
                    let dy = point.y - start.y;
                    let extent = dx.abs().max(dy.abs());
                    let sign_x = if dx < 0.0 { -1.0 } else { 1.0 };
                    let sign_y = if dy < 0.0 { -1.0 } else { 1.0 };
                    point = DocPoint::new(start.x + extent * sign_x, start.y + extent * sign_y);
                }
                *current = point;
                self.guides.clear();
            }
            DragState::Move {
                node_id,
                start_mouse,
                original,
                ..
            } => {
                let mut dx = point_in_doc.x - start_mouse.x;
                let mut dy = point_in_doc.y - start_mouse.y;
                if event.modifiers.shift {
                    if dx.abs() >= dy.abs() {
                        dy = 0.0;
                    } else {
                        dx = 0.0;
                    }
                }
                let moved = Rect {
                    x: original.x + dx,
                    y: original.y + dy,
                    ..*original
                };
                let candidates = self.doc.visible_rects_except(*node_id);
                let outcome = snap_move(
                    moved,
                    &candidates,
                    self.doc.page_rect(),
                    self.snap_threshold(),
                );
                self.guides = outcome.guides;
                if let Some(node) = self.doc.node_mut(*node_id) {
                    node.rect = outcome.rect;
                }
            }
            DragState::Resize {
                node_id,
                handle,
                original,
                ..
            } => {
                let zoom = self.viewport.get().zoom;
                let min_size = (MIN_SHAPE_PX / zoom).clamp(1.0, 64.0);
                let mut left = original.x;
                let mut right = original.right();
                let mut top = original.y;
                let mut bottom = original.bottom();

                if handle.moves_west() {
                    left = point_in_doc.x.min(right - min_size);
                }
                if handle.moves_east() {
                    right = point_in_doc.x.max(left + min_size);
                }
                if handle.moves_north() {
                    top = point_in_doc.y.min(bottom - min_size);
                }
                if handle.moves_south() {
                    bottom = point_in_doc.y.max(top + min_size);
                }

                let resized = Rect::new(left, top, right - left, bottom - top);
                let candidates = self.doc.visible_rects_except(*node_id);
                let outcome = snap_resize(
                    resized,
                    *handle,
                    &candidates,
                    self.doc.page_rect(),
                    self.snap_threshold(),
                    min_size,
                );
                self.guides = outcome.guides;

                let is_image = self
                    .doc
                    .node(*node_id)
                    .is_some_and(|node| matches!(&node.content, NodeContent::Image(_)));
                let is_corner = (handle.moves_west() || handle.moves_east())
                    && (handle.moves_north() || handle.moves_south());
                let final_rect = if is_image && is_corner && !event.modifiers.shift {
                    preserve_image_aspect(outcome.rect, *original, *handle, min_size)
                } else {
                    outcome.rect
                };

                if let Some(node) = self.doc.node_mut(*node_id) {
                    node.rect = final_rect;
                }
            }
            DragState::None => {}
        }

        self.drag = drag;
        self.hover_node = None;
        self.hover_handle = None;
        cx.notify();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_active() {
            self.finish_drag(cx);
        }
        self.refresh_hover(event.position);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_active() {
            return;
        }
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(delta) => (delta.x.as_f32(), delta.y.as_f32()),
            ScrollDelta::Lines(delta) => (delta.x * 24.0, delta.y * 24.0),
        };

        if event.modifiers.control {
            let factor = 1.1_f32.powf(-dy / 120.0);
            self.zoom_at(event.position, factor, cx);
        } else {
            let viewport = self.viewport.get();
            self.viewport.set(Viewport {
                zoom: viewport.zoom,
                pan: point(
                    px(viewport.pan.x.as_f32() - dx),
                    px(viewport.pan.y.as_f32() - dy),
                ),
            });
            self.auto_fit.set(false);
            cx.notify();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;

        if self.settings_open {
            if key == "escape" {
                self.close_settings(cx);
            }
            return;
        }

        if modifiers.control {
            match key {
                "z" if modifiers.shift => self.redo(cx),
                "z" => self.undo(cx),
                "y" => self.redo(cx),
                "d" => self.duplicate_selection(cx),
                "0" => self.fit_view(cx),
                "1" => self.actual_size(cx),
                "=" | "+" => self.zoom_in(cx),
                "-" | "_" => self.zoom_out(cx),
                "]" => self.bring_forward(cx),
                "[" => self.send_backward(cx),
                _ => {}
            }
            return;
        }

        match key {
            "i" => self.import_image(window, cx),
            "v" => self.set_tool(Tool::Select, window, cx),
            "r" => self.set_tool(Tool::Rectangle, window, cx),
            "o" => self.set_tool(Tool::Ellipse, window, cx),
            "h" => self.set_tool(Tool::Hand, window, cx),
            "escape" => {
                if self.drag.is_active() {
                    self.cancel_drag(cx);
                } else {
                    self.selection = None;
                    self.hover_node = None;
                    self.hover_handle = None;
                    cx.notify();
                }
            }
            "delete" | "backspace" => self.delete_selection(cx),
            "space" => {
                if !self.space_down {
                    self.space_down = true;
                    cx.notify();
                }
            }
            "left" => {
                let step = if modifiers.shift { 10.0 } else { 1.0 };
                self.nudge(-step, 0.0, cx);
            }
            "right" => {
                let step = if modifiers.shift { 10.0 } else { 1.0 };
                self.nudge(step, 0.0, cx);
            }
            "up" => {
                let step = if modifiers.shift { 10.0 } else { 1.0 };
                self.nudge(0.0, -step, cx);
            }
            "down" => {
                let step = if modifiers.shift { 10.0 } else { 1.0 };
                self.nudge(0.0, step, cx);
            }
            _ => {}
        }
    }

    fn handle_key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "space" && self.space_down {
            self.space_down = false;
            cx.notify();
        }
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.settings_open {
            return self.settings_view(cx);
        }
        div()
            .id("danva-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(Self::handle_key_up))
            .on_drop(cx.listener(Self::handle_file_drop))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
            .text_sm()
            .child(self.top_bar(window, cx))
            .child(hdivider())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .overflow_hidden()
                    .child(self.tool_rail(cx))
                    .child(vdivider())
                    .child(self.left_panel(cx))
                    .child(vdivider())
                    .child(self.canvas_view(cx))
                    .child(vdivider())
                    .child(self.right_panel(cx)),
            )
            .child(hdivider())
            .child(self.status_bar(window))
    }
}

fn pipeline_stage_label(stage: u8) -> &'static str {
    match stage {
        0 => "Upscale",
        1 => "Quitando fondo",
        2 => "Vectorizando",
        _ => "Procesando",
    }
}

fn format_size(bytes: u64) -> String {
    format!("{:.0} MB", bytes as f64 / 1_000_000.0)
}

fn hdivider() -> Div {
    div().flex_none().h(px(1.0)).w_full().bg(rgb(theme::BORDER))
}

fn vdivider() -> Div {
    div().flex_none().w(px(1.0)).h_full().bg(rgb(theme::BORDER))
}

fn section_header(text: &'static str) -> Div {
    div()
        .px_3()
        .pt_3()
        .pb_2()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::MUTED))
        .child(text)
}

fn layers_header(count: usize) -> Div {
    div()
        .px_3()
        .pt_3()
        .pb_2()
        .flex()
        .justify_between()
        .items_center()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::MUTED))
                .child("CAPAS"),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::DIM))
                .child(format!("{count}")),
        )
}

fn inspector_label(text: &'static str, value: Option<String>) -> Div {
    div()
        .flex()
        .justify_between()
        .items_center()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::MUTED))
                .child(text),
        )
        .when_some(value, |row, value| {
            row.child(div().text_xs().text_color(rgb(theme::DIM)).child(value))
        })
}

fn property_grid(rect: Rect) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .gap_2()
                .child(property_card("X", format!("{:.0}", rect.x)))
                .child(property_card("Y", format!("{:.0}", rect.y))),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(property_card("ANCHO", format!("{:.0}", rect.width)))
                .child(property_card("ALTO", format!("{:.0}", rect.height))),
        )
}

fn property_card(label: &'static str, value: String) -> Div {
    div()
        .flex_1()
        .p_2()
        .rounded_md()
        .bg(rgb(theme::PANEL_ALT))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .child(div().text_xs().text_color(rgb(theme::MUTED)).child(label))
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(value),
        )
}

fn effective_dpi(image_width: u32, document_dpi: f32, placed_width: f32) -> f32 {
    if placed_width > 0.001 {
        image_width as f32 * document_dpi / placed_width
    } else {
        0.0
    }
}

fn preserve_image_aspect(rect: Rect, original: Rect, handle: ResizeHandle, min_size: f32) -> Rect {
    let aspect = (original.width / original.height.max(0.001)).max(0.001);
    let width_delta = (rect.width - original.width).abs() / original.width.max(0.001);
    let height_delta = (rect.height - original.height).abs() / original.height.max(0.001);

    let (mut width, mut height) = if width_delta >= height_delta {
        let width = rect.width.max(min_size);
        (width, width / aspect)
    } else {
        let height = rect.height.max(min_size);
        (height * aspect, height)
    };

    if height < min_size {
        height = min_size;
        width = height * aspect;
    }
    if width < min_size {
        width = min_size;
        height = width / aspect;
    }

    let x = if handle.moves_west() {
        original.right() - width
    } else {
        original.x
    };
    let y = if handle.moves_north() {
        original.bottom() - height
    } else {
        original.y
    };

    Rect::new(x, y, width, height)
}

fn info_row(label: &'static str, value: String, color: u32) -> Div {
    div()
        .flex()
        .justify_between()
        .items_center()
        .gap_2()
        .child(div().text_xs().text_color(rgb(theme::MUTED)).child(label))
        .child(div().text_xs().text_color(rgb(color)).child(value))
}

fn pick_image_path() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Importar imagen")
        .add_filter(
            "Imágenes",
            &["png", "jpg", "jpeg", "jfif", "webp", "bmp", "tif", "tiff"],
        )
        .pick_file()
}

fn svg_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || matches!(character, ' ' | '-' | '_' | '.') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    if trimmed.is_empty() {
        "danva.svg".to_string()
    } else {
        format!("{trimmed}.svg")
    }
}

fn shortcut_row(key: &'static str, label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .min_w(px(34.0))
                .h(px(20.0))
                .px_1()
                .rounded_sm()
                .bg(rgb(theme::PANEL_HOVER))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .flex()
                .justify_center()
                .items_center()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(key),
        )
        .child(div().text_xs().text_color(rgb(theme::MUTED)).child(label))
}

fn dot(color: u32) -> Div {
    div().size(px(8.0)).rounded_full().bg(rgb(color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_dpi_scales_with_placed_width() {
        assert!((effective_dpi(1200, 300.0, 1200.0) - 300.0).abs() < 0.01);
        assert!((effective_dpi(1200, 300.0, 1581.0) - 227.7).abs() < 0.1);
        assert_eq!(effective_dpi(1200, 300.0, 0.0), 0.0);
    }

    #[test]
    fn corner_resize_preserves_aspect_on_southeast() {
        let original = Rect::new(100.0, 100.0, 1200.0, 800.0);
        let resized = Rect::new(100.0, 100.0, 1500.0, 800.0);
        let result = preserve_image_aspect(resized, original, ResizeHandle::SouthEast, 4.0);
        assert!((result.width / result.height - 1.5).abs() < 0.001);
        assert!((result.width - 1500.0).abs() < 0.01);
        assert!((result.height - 1000.0).abs() < 0.01);
        assert_eq!(result.x, 100.0);
        assert_eq!(result.y, 100.0);
    }

    #[test]
    fn corner_resize_anchors_the_opposite_corner() {
        let original = Rect::new(100.0, 100.0, 1200.0, 800.0);
        let resized = Rect::new(-200.0, 0.0, 1500.0, 900.0);
        let result = preserve_image_aspect(resized, original, ResizeHandle::NorthWest, 4.0);
        assert!((result.width / result.height - 1.5).abs() < 0.001);
        assert!((result.right() - original.right()).abs() < 0.01);
        assert!((result.bottom() - original.bottom()).abs() < 0.01);
    }
}
