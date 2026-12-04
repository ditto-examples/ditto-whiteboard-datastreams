use eframe::egui::{self, Color32, FontFamily, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use whiteboard_core::*;
use whiteboard_transport::{config::Config, AppHandle, Command, Gesture};

fn main() -> eframe::Result<()> {
    let handle = Config::load().and_then(AppHandle::start);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280., 820.])
            .with_min_inner_size([800., 500.]),
        ..Default::default()
    };
    eframe::run_native(
        "Whiteboard · Rust",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::light());
            install_fonts(&cc.egui_ctx);
            Ok(Box::new(Whiteboard::new(handle)))
        }),
    )
}
struct Whiteboard {
    handle: Option<AppHandle>,
    error: String,
    tool: Tool,
    color: i32,
    text: String,
    text_size: i32,
    font: TextFont,
    name: String,
    profile_loaded: bool,
    gesture: Option<Gesture>,
    zoom: f32,
    pan: Vec2,
    confirm_clear: bool,
    diagnostics: bool,
}
impl Whiteboard {
    fn new(handle: anyhow::Result<AppHandle>) -> Self {
        let (handle, error) = match handle {
            Ok(h) => (Some(h), String::new()),
            Err(e) => (None, e.to_string()),
        };
        Self {
            handle,
            error,
            tool: Tool::Pen,
            color: PALETTE[1],
            text: "Hello".into(),
            text_size: 48,
            font: TextFont::System,
            name: String::new(),
            profile_loaded: false,
            gesture: None,
            zoom: 1.,
            pan: Vec2::ZERO,
            confirm_clear: false,
            diagnostics: false,
        }
    }
    fn submit(&mut self, c: Command) {
        if let Some(h) = &self.handle {
            if let Err(e) = h.submit(c) {
                self.error = e.to_string();
            }
        }
    }
    fn gesture(&self, p: Point) -> Gesture {
        Gesture {
            tool: self.tool,
            points: vec![p],
            color: self.color,
            text: self.text.clone(),
            size: self.text_size,
            font: self.font,
            id: uuid::Uuid::new_v4().to_string(),
        }
    }
}
impl Whiteboard {
    fn show(&mut self, ctx: &egui::Context) {
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
        let view = self.handle.as_ref().map(|h| h.view()).unwrap_or_default();
        if !self.profile_loaded {
            if let Some(p) = &view.profile {
                self.name = p.display_name.clone();
                self.color = p.color_argb;
                self.profile_loaded = true;
            }
        }
        egui::TopBottomPanel::top("title").show(ctx, |ui| {
            ui.add_space(8.);
            ui.horizontal(|ui| {
                ui.heading("Whiteboard");
                ui.label("Rust / Data Streams");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Transport").clicked() {
                        self.diagnostics = !self.diagnostics;
                    }
                    if ui
                        .button(if view.paused {
                            "Resume nearby"
                        } else {
                            "Pause nearby"
                        })
                        .clicked()
                    {
                        self.submit(Command::Pause(!view.paused));
                    }
                });
            });
            ui.label(&view.status);
            if !self.error.is_empty() {
                ui.colored_label(Color32::DARK_RED, &self.error);
            }
            ui.add_space(6.);
        });
        egui::SidePanel::left("tools")
            .resizable(false)
            .default_width(180.)
            .show(ctx, |ui| {
                ui.add_space(12.);
                ui.label("TOOLS");
                ui.add_enabled_ui(view.ready, |ui| {
                    for (tool, label) in [
                        (Tool::Pen, "Pen"),
                        (Tool::Line, "Line"),
                        (Tool::Rectangle, "Rectangle"),
                        (Tool::Ellipse, "Ellipse"),
                        (Tool::Text, "Text"),
                        (Tool::Eraser, "Eraser"),
                        (Tool::Hand, "Hand / pan"),
                    ] {
                        if ui.selectable_label(self.tool == tool, label).clicked() {
                            self.tool = tool;
                            self.gesture = None;
                        }
                    }
                    ui.separator();
                    ui.label("COLOR");
                    ui.horizontal_wrapped(|ui| {
                        for c in PALETTE {
                            let label = if c == self.color { "●" } else { "  " };
                            if ui
                                .add(egui::Button::new(label).fill(color(c)))
                                .on_hover_text(format!("#{:06X}", c as u32 & 0xffffff))
                                .clicked()
                            {
                                self.color = c;
                            }
                        }
                    });
                    if self.tool == Tool::Text {
                        ui.separator();
                        ui.label("TEXT");
                        ui.text_edit_singleline(&mut self.text);
                        ui.add(egui::Slider::new(&mut self.text_size, 12..=200).text("Size"));
                        egui::ComboBox::from_label("Font")
                            .selected_text(format!("{:?}", self.font))
                            .show_ui(ui, |ui| {
                                for font in [
                                    TextFont::System,
                                    TextFont::Rounded,
                                    TextFont::Serif,
                                    TextFont::Monospaced,
                                ] {
                                    ui.selectable_value(&mut self.font, font, format!("{font:?}"));
                                }
                            });
                        ui.small("Click the board to place text.");
                    }
                    ui.separator();
                    ui.add(egui::Slider::new(&mut self.zoom, 0.25..=4.).text("Zoom"));
                    if ui.button("Fit board").clicked() {
                        self.zoom = 1.;
                        self.pan = Vec2::ZERO;
                    }
                    if ui.button("Clear board…").clicked() {
                        self.confirm_clear = true;
                    }
                    ui.separator();
                    ui.label("YOUR PROFILE");
                    ui.text_edit_singleline(&mut self.name);
                    if ui.button("Save profile").clicked() {
                        self.submit(Command::Profile {
                            display_name: self.name.clone(),
                            color: self.color,
                        });
                    }
                });
                ui.separator();
                ui.label(format!("PEOPLE ({})", view.people.len() + 1));
                ui.label(format!("{} (you)", self.name));
                for (p, ready) in &view.people {
                    ui.horizontal(|ui| {
                        ui.colored_label(color(p.color_argb), "●");
                        ui.label(&p.display_name);
                    });
                    ui.small(if *ready {
                        "In sync"
                    } else {
                        "Connecting / repairing"
                    });
                }
                ui.separator();
                ui.small("Board history lasts while a peer is running.");
            });
        if self.diagnostics {
            egui::SidePanel::right("diagnostics")
                .default_width(300.)
                .show(ctx, |ui| {
                    ui.heading("Transport");
                    ui.label(format!("{} accepted operations", view.operations));
                    ui.label("Protocol 5 · demo · 3840 × 2160");
                    ui.label("wb_live · unreliable / 30 Hz");
                    ui.label("wb_state · reliable / ordered");
                    ui.label("State digest (SHA-256)");
                    ui.monospace(&view.digest);
                    if let Some(p) = &view.profile {
                        ui.label("Your peer key");
                        ui.monospace(&p.peer_key);
                    }
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for message in &view.diagnostics {
                            ui.label(message);
                        }
                    });
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::from_rgb(228, 230, 234)))
            .show(ctx, |ui| {
                let (response, painter) =
                    ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
                let fit = (response.rect.width() / WIDTH as f32)
                    .min(response.rect.height() / HEIGHT as f32)
                    * 0.95;
                let scale = fit * self.zoom;
                let size = Vec2::new(WIDTH as f32 * scale, HEIGHT as f32 * scale);
                let origin = response.rect.center() - size / 2. + self.pan;
                let paper = Rect::from_min_size(origin, size);
                painter.rect_filled(paper, 0., Color32::WHITE);
                let painter = painter.with_clip_rect(paper.intersect(response.rect));
                for object in &view.board.objects {
                    paint_object(&painter, object, origin, scale, false);
                }
                for preview in &view.previews {
                    let g = Gesture {
                        tool: preview.tool,
                        points: preview.points.clone(),
                        color: preview.color,
                        text: String::new(),
                        size: 48,
                        font: TextFont::System,
                        id: preview.gesture.clone(),
                    };
                    paint_gesture(&painter, &g, origin, scale);
                }
                if let Some(g) = &self.gesture {
                    paint_gesture(&painter, g, origin, scale);
                }
                if !view.ready {
                    return;
                }
                let pointer = response.interact_pointer_pos();
                let logical = |p: Pos2| {
                    Point::new(
                        ((p.x - origin.x) / scale).round() as i32,
                        ((p.y - origin.y) / scale).round() as i32,
                    )
                    .clamped()
                };
                if self.tool == Tool::Hand {
                    if response.dragged() {
                        self.pan += ctx.input(|i| i.pointer.delta());
                    }
                    return;
                }
                if self.tool == Tool::Text {
                    if response.clicked() {
                        if let Some(p) = pointer.filter(|p| paper.contains(*p)) {
                            self.submit(Command::Commit(self.gesture(logical(p))));
                        }
                    }
                    return;
                }
                if response.drag_started() {
                    if let Some(p) = pointer.filter(|p| paper.contains(*p)) {
                        self.gesture = Some(self.gesture(logical(p)));
                    }
                }
                if response.dragged() {
                    if let (Some(g), Some(p)) = (&mut self.gesture, pointer) {
                        let point = logical(p);
                        if g.points.last() != Some(&point) {
                            g.points.push(point);
                            if g.points.len() > 4096 {
                                g.points = geometry::sample(&g.points, 2048);
                            }
                        }
                        if let Some(h) = &self.handle {
                            h.live.push(g.clone());
                        }
                    }
                }
                if response.drag_stopped() {
                    if let Some(g) = self.gesture.take() {
                        self.submit(Command::Commit(g));
                    }
                }
                if response.clicked() {
                    if let Some(p) = pointer.filter(|p| paper.contains(*p)) {
                        if matches!(self.tool, Tool::Pen | Tool::Eraser) {
                            self.submit(Command::Commit(self.gesture(logical(p))));
                        }
                    }
                }
            });
        if self.confirm_clear {
            egui::Window::new("Clear shared board?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("This clears the board for all connected peers.");
                    ui.horizontal(|ui| {
                        if ui.button("Clear board").clicked() {
                            self.submit(Command::Clear);
                            self.confirm_clear = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_clear = false;
                        }
                    });
                });
        }
    }
}
fn color(argb: i32) -> Color32 {
    let n = argb as u32;
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}
fn paint_object(p: &egui::Painter, o: &Object, origin: Pos2, scale: f32, preview: bool) {
    let point = |a: Point| origin + Vec2::new(a.x as f32 * scale, a.y as f32 * scale);
    let mut c = color(o.color());
    if preview {
        c = c.gamma_multiply(0.5);
    }
    let stroke = Stroke::new((o.width() as f32 * scale).max(1.), c);
    match o {
        Object::Text {
            anchor,
            text,
            size,
            font,
            ..
        } => {
            let family = match font {
                TextFont::Monospaced => FontFamily::Monospace,
                TextFont::Rounded => FontFamily::Name("rounded".into()),
                TextFont::Serif => FontFamily::Name("serif".into()),
                TextFont::System => FontFamily::Proportional,
            };
            p.text(
                point(*anchor),
                egui::Align2::LEFT_BOTTOM,
                text,
                FontId::new(*size as f32 * scale, family),
                c,
            );
        }
        Object::Freehand { points, .. } if points.len() == 1 => {
            p.circle_filled(point(points[0]), stroke.width / 2., c);
        }
        _ => {
            for (a, b) in geometry::object_segments(o) {
                p.line_segment([point(a), point(b)], stroke);
            }
        }
    }
}
fn paint_gesture(p: &egui::Painter, g: &Gesture, origin: Pos2, scale: f32) {
    if g.points.is_empty() {
        return;
    }
    if g.tool == Tool::Eraser {
        for point in geometry::sample(&g.points, 32) {
            p.circle_stroke(
                origin + Vec2::new(point.x as f32 * scale, point.y as f32 * scale),
                40. * scale,
                Stroke::new(1., Color32::GRAY),
            );
        }
        return;
    }
    if g.tool == Tool::Text {
        return;
    }
    let id = OperationId {
        sender_peer_key: "preview".into(),
        sender_sequence: 1,
    };
    let stamp = Stamp {
        lamport: 1,
        peer_key: "preview".into(),
        sender_sequence: 1,
    };
    if let Ok(Operation::Commit { board_object, .. }) = g.operation(id, stamp) {
        paint_object(p, &board_object, origin, scale, true);
    }
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, path) in [
        ("serif", "/System/Library/Fonts/Supplemental/Georgia.ttf"),
        (
            "rounded",
            "/System/Library/Fonts/Supplemental/Arial Rounded Bold.ttf",
        ),
    ] {
        let mut family = fonts.families[&FontFamily::Proportional].clone();
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.into(), egui::FontData::from_owned(bytes).into());
            family.insert(0, name.into());
        }
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }
    ctx.set_fonts(fonts);
}

impl eframe::App for Whiteboard {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.show(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_session_and_canvas_render_every_tool_without_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let handle = AppHandle::start(Config {
            data_dir: directory.path().into(),
            credentials: None,
        })
        .unwrap();
        let mut app = Whiteboard::new(Ok(handle));
        let context = egui::Context::default();
        install_fonts(&context);
        for _ in 0..200 {
            if app.handle.as_ref().unwrap().view().ready {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.handle.as_ref().unwrap().view().ready);
        for tool in [
            Tool::Pen,
            Tool::Line,
            Tool::Rectangle,
            Tool::Ellipse,
            Tool::Text,
            Tool::Eraser,
            Tool::Hand,
        ] {
            app.tool = tool;
            app.diagnostics = true;
            if tool != Tool::Hand {
                let mut gesture = app.gesture(Point::new(100, 100));
                gesture.points.push(Point::new(200, 200));
                app.submit(Command::Commit(gesture));
            }
            let output = context.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280., 820.))),
                    ..Default::default()
                },
                |ctx| app.show(ctx),
            );
            assert!(!output.shapes.is_empty());
        }
        for _ in 0..200 {
            if app.handle.as_ref().unwrap().view().operations >= 7 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let view = app.handle.as_ref().unwrap().view();
        assert_eq!(view.operations, 7);
        assert!(view.status.contains("Local preview"));
        assert!(view.diagnostics.is_empty());
        app.submit(Command::Clear);
        app.submit(Command::Pause(true));
        for _ in 0..200 {
            if app.handle.as_ref().unwrap().view().paused {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let view = app.handle.as_ref().unwrap().view();
        assert!(view.board.objects.is_empty());
        assert!(view.paused);
    }
}
