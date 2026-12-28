//! `omniput arrange`: a small window to place the paired computers around
//! this one, opened from the tray menu. Drag a computer onto a side of this
//! computer's screen, or back to the list to take it off. On each edge that
//! has a computer, a bar shows the half that switches; click the other half
//! to use it instead. Save hands the layout to the running app.
//!
//! The window runs as the normal user and never sees input. Where the
//! layout is kept differs per OS, behind [`Store`]. Text uses the system's
//! own font, so no font files are bundled.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, LayerId, Order, Pos2, Rect, Sense, Stroke,
    StrokeKind, Vec2,
};
use omniput_core::layout::{Half, Side};

/// A paired computer, in hotkey order.
#[derive(Clone, Debug, PartialEq)]
pub struct Computer {
    pub name: String,
    /// None: not known here (the window can't ask the app).
    pub connected: Option<bool>,
}

/// For each side ([`Side::index`] order): which computer (an index into the
/// list) and the half of the edge that switches to it.
pub type Sides = [Option<(usize, Half)>; 4];

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub computers: Vec<Computer>,
    pub sides: Sides,
}

/// Where the layout lives.
pub trait Store {
    fn load(&mut self) -> Result<Model, String>;
    fn save(&mut self, sides: &Sides) -> Result<(), String>;
    /// A note shown under the picture, such as edges not working here.
    fn note(&self) -> Option<String> {
        None
    }
}

pub fn run(mut store: Box<dyn Store>) -> Result<(), String> {
    let model = store.load()?;
    let font = system_font()?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Computer layout - Omniput")
            .with_inner_size([620.0, 560.0])
            .with_min_inner_size([520.0, 480.0]),
        ..Default::default()
    };
    let app = Arrange {
        saved: model.sides,
        model,
        store,
        message: None,
        dragging: None,
    };
    eframe::run_native(
        "Omniput arrange",
        options,
        Box::new(|cc| {
            let mut fonts = egui::FontDefinitions::empty();
            fonts
                .font_data
                .insert("system".into(), Arc::new(egui::FontData::from_owned(font)));
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.insert(family, vec!["system".into()]);
            }
            cc.egui_ctx.set_fonts(fonts);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("could not open the window: {e}"))
}

/// A sans-serif font file that comes with the system.
fn system_font() -> Result<Vec<u8>, String> {
    let mut paths: Vec<std::path::PathBuf> = vec![];
    #[cfg(windows)]
    {
        let fonts = std::path::PathBuf::from(
            std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()),
        )
        .join("Fonts");
        paths.extend(["segoeui.ttf", "arial.ttf"].map(|f| fonts.join(f)));
    }
    #[cfg(target_os = "linux")]
    {
        // fontconfig's choice first, then common places.
        if let Ok(out) = std::process::Command::new("fc-match")
            .args(["-f", "%{file}", "sans-serif"])
            .output()
            && out.status.success()
        {
            paths.push(String::from_utf8_lossy(&out.stdout).trim().into());
        }
        paths.extend(
            [
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
            ]
            .map(Into::into),
        );
    }
    paths
        .iter()
        .filter(|p| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            ["ttf", "otf", "TTF", "OTF"].contains(&ext)
        })
        .find_map(|p| std::fs::read(p).ok())
        .ok_or_else(|| "no system font found to draw the window with.".to_string())
}

struct Arrange {
    model: Model,
    saved: Sides,
    store: Box<dyn Store>,
    message: Option<(bool, String)>, // (is an error, text)
    dragging: Option<usize>,
}

const ACCENT: Color32 = Color32::from_rgb(0x2F, 0x6F, 0xEB);
const MINT: Color32 = Color32::from_rgb(0x2D, 0xC2, 0xA8);
const TILE_W: f32 = 170.0;
const TILE_H: f32 = 92.0;
const GAP: f32 = 14.0;
const CHIP_H: f32 = 30.0;

impl eframe::App for Arrange {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::bottom("buttons").show(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let changed = self.model.sides != self.saved;
                if ui.add_enabled(changed, egui::Button::new("Save")).clicked() {
                    self.save();
                }
                if ui
                    .add_enabled(changed, egui::Button::new("Undo changes"))
                    .clicked()
                {
                    self.model.sides = self.saved;
                    self.message = None;
                }
                if ui.button("Close").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if let Some((error, text)) = &self.message {
                    let color = if *error {
                        ui.visuals().error_fg_color
                    } else {
                        ui.visuals().weak_text_color()
                    };
                    ui.colored_label(color, text);
                }
            });
            ui.add_space(8.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Computer layout");
            ui.label(
                "Place each paired computer on the side of this screen where it is located. \
                 Moving the pointer against the highlighted half of that edge switches \
                 control to it; select the other half of an edge to use it instead. \
                 Press Ctrl+Alt+1 to return to this computer.",
            );
            if let Some(note) = self.store.note() {
                ui.colored_label(ui.visuals().warn_fg_color, note);
            }
            ui.add_space(6.0);
            self.picture(ui);
        });
    }
}

impl Arrange {
    fn save(&mut self) {
        match self.store.save(&self.model.sides) {
            Ok(()) => {
                self.saved = self.model.sides;
                self.message = Some((false, "Saved.".into()));
            }
            Err(e) => self.message = Some((true, e)),
        }
    }

    fn side_of(&self, computer: usize) -> Option<Side> {
        Side::ALL
            .into_iter()
            .find(|s| self.model.sides[s.index()].is_some_and(|(c, _)| c == computer))
    }

    /// Put `computer` on `side` (None: take it off). A computer already on
    /// that side swaps to where the dragged one was.
    fn place(&mut self, computer: usize, side: Option<Side>) {
        let from = self.side_of(computer);
        if from == side {
            return;
        }
        let half_of =
            |s: Side, sides: &Sides| sides[s.index()].map_or(s.default_half(), |(_, h)| h);
        let sides = &mut self.model.sides;
        let occupant = side.and_then(|s| sides[s.index()]).map(|(c, _)| c);
        if let Some(f) = from {
            sides[f.index()] = None;
        }
        if let Some(s) = side {
            let half = half_of(s, sides);
            sides[s.index()] = Some((computer, half));
        }
        if let (Some(other), Some(f)) = (occupant, from) {
            sides[f.index()] = Some((other, f.default_half()));
        }
        self.message = None;
    }

    fn picture(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let list_h = CHIP_H + 40.0;
        let center = Pos2::new(area.center().x, area.top() + (area.height() - list_h) / 2.0);
        let here = Rect::from_center_size(center, Vec2::new(TILE_W, TILE_H));
        let off = Vec2::new(TILE_W + GAP, TILE_H + GAP);
        let slot_rect = |side: Side| {
            let d = match side {
                Side::Left => Vec2::new(-off.x, 0.0),
                Side::Right => Vec2::new(off.x, 0.0),
                Side::Top => Vec2::new(0.0, -off.y),
                Side::Bottom => Vec2::new(0.0, off.y),
            };
            here.translate(d)
        };
        let list = Rect::from_min_max(
            Pos2::new(area.left(), area.bottom() - list_h),
            area.right_bottom(),
        );
        let painter = ui.painter().clone();
        let visuals = ui.visuals().clone();
        let pointer = ui.ctx().pointer_interact_pos();
        let dragging = self.dragging.is_some();

        // This computer, with the switching half of each placed edge.
        painter.rect(
            here,
            CornerRadius::same(10),
            ACCENT,
            Stroke::NONE,
            StrokeKind::Inside,
        );
        painter.text(
            here.center(),
            Align2::CENTER_CENTER,
            "This computer",
            FontId::proportional(15.0),
            Color32::WHITE,
        );
        for side in Side::ALL {
            let Some((_, half)) = self.model.sides[side.index()] else {
                continue;
            };
            for h in side.halves() {
                let bar = edge_bar(here, side, h);
                let id = ui.scope_id().with(("half", side.index(), h.name()));
                let response = ui.interact(bar.expand(4.0), id, Sense::click());
                let active = h == half;
                let color = if active {
                    MINT
                } else if response.hovered() {
                    Color32::from_white_alpha(120)
                } else {
                    Color32::from_white_alpha(40)
                };
                painter.rect_filled(bar, CornerRadius::same(2), color);
                if response.clicked() && !active {
                    if let Some(p) = &mut self.model.sides[side.index()] {
                        p.1 = h;
                    }
                    self.message = None;
                }
                response.on_hover_text(format!(
                    "{} half of the {} edge{}",
                    capital(h.name()),
                    side.name(),
                    if active {
                        " (switches)"
                    } else {
                        ": click to use it"
                    }
                ));
            }
        }

        // The four places around it.
        let mut drop: Option<Option<Side>> = None;
        for side in Side::ALL {
            let rect = slot_rect(side);
            let hovered = dragging && pointer.is_some_and(|p| rect.contains(p));
            if hovered {
                drop = Some(Some(side));
            }
            let stroke = if hovered {
                Stroke::new(2.0, ACCENT)
            } else {
                Stroke::new(1.0, visuals.weak_text_color())
            };
            painter.rect(
                rect,
                CornerRadius::same(10),
                visuals.extreme_bg_color,
                stroke,
                StrokeKind::Inside,
            );
            if self.model.sides[side.index()].is_none() {
                for (dy, text) in [(-9.0, capital(side.name())), (9.0, "empty".into())] {
                    painter.text(
                        rect.center() + Vec2::new(0.0, dy),
                        Align2::CENTER_CENTER,
                        text,
                        FontId::proportional(13.0),
                        visuals.weak_text_color(),
                    );
                }
            }
        }

        // Computers not placed.
        let list_hovered = dragging && pointer.is_some_and(|p| list.contains(p));
        if list_hovered {
            drop = Some(None);
        }
        painter.rect(
            list,
            CornerRadius::same(8),
            Color32::TRANSPARENT,
            Stroke::new(
                if list_hovered { 2.0 } else { 1.0 },
                if list_hovered {
                    ACCENT
                } else {
                    visuals.weak_text_color()
                },
            ),
            StrokeKind::Inside,
        );
        painter.text(
            list.left_top() + Vec2::new(10.0, 8.0),
            Align2::LEFT_TOP,
            "Not placed (switch with the Ctrl+Alt hotkeys only)",
            FontId::proportional(12.0),
            visuals.weak_text_color(),
        );

        // The computers themselves, each draggable.
        let mut x = list.left() + 10.0;
        let mut released: Option<usize> = None;
        for i in 0..self.model.computers.len() {
            let computer = self.model.computers[i].clone();
            let hotkey = format!("Ctrl+Alt+{}", i + 2);
            let label = format!("{}  ({hotkey})", computer.name);
            let rect = match self.side_of(i) {
                Some(side) => slot_rect(side).shrink(10.0),
                None => {
                    let w = text_width(ui, &label) + 34.0;
                    let r = Rect::from_min_size(
                        Pos2::new(x, list.bottom() - CHIP_H - 8.0),
                        Vec2::new(w, CHIP_H),
                    );
                    x += w + 8.0;
                    r
                }
            };
            let id = ui.scope_id().with(("computer", i));
            let response = ui.interact(rect, id, Sense::drag());
            if response.drag_started() {
                self.dragging = Some(i);
            }
            if response.drag_stopped() {
                released = Some(i);
            }
            let held = self.dragging == Some(i) && response.dragged();
            let shown = match (held, pointer) {
                (true, Some(p)) => Rect::from_center_size(p, rect.size()),
                _ => rect,
            };
            let paint = if held {
                ui.ctx()
                    .layer_painter(LayerId::new(Order::Tooltip, ui.scope_id().with("dragged")))
            } else {
                painter.clone()
            };
            let tall = shown.height() > CHIP_H + 4.0;
            let lines = if tall {
                [computer.name.as_str(), hotkey.as_str()]
            } else {
                [label.as_str(), ""]
            };
            chip(&paint, shown, lines, computer.connected, &visuals, held);
            response
                .on_hover_cursor(egui::CursorIcon::Grab)
                .on_hover_text("Drag to a side of this screen, or back to this list");
        }
        if let Some(i) = released {
            if let Some(target) = drop {
                self.place(i, target);
            }
            self.dragging = None;
        }
        ui.allocate_rect(area, Sense::hover());
    }
}

/// The bar along `side` of `tile` covering `half` of it.
fn edge_bar(tile: Rect, side: Side, half: Half) -> Rect {
    let t = 6.0;
    let (along, mid) = match side {
        Side::Left | Side::Right => (tile.y_range(), tile.center().y),
        Side::Top | Side::Bottom => (tile.x_range(), tile.center().x),
    };
    let span = match half {
        Half::Top | Half::Left => (along.min + 8.0, mid - 2.0),
        Half::Bottom | Half::Right => (mid + 2.0, along.max - 8.0),
    };
    match side {
        Side::Left => Rect::from_x_y_ranges(tile.left()..=tile.left() + t, span.0..=span.1),
        Side::Right => Rect::from_x_y_ranges(tile.right() - t..=tile.right(), span.0..=span.1),
        Side::Top => Rect::from_x_y_ranges(span.0..=span.1, tile.top()..=tile.top() + t),
        Side::Bottom => Rect::from_x_y_ranges(span.0..=span.1, tile.bottom() - t..=tile.bottom()),
    }
}

/// A computer: one line in the list, or its name over its hotkey when placed.
fn chip(
    painter: &egui::Painter,
    rect: Rect,
    [first, second]: [&str; 2],
    connected: Option<bool>,
    visuals: &egui::Visuals,
    lifted: bool,
) {
    let fill = if lifted {
        visuals.selection.bg_fill
    } else {
        visuals.widgets.inactive.bg_fill
    };
    painter.rect(
        rect,
        CornerRadius::same(8),
        fill,
        Stroke::new(1.0, ACCENT),
        StrokeKind::Inside,
    );
    let dot = |at: Pos2| {
        if let Some(up) = connected {
            let color = if up { MINT } else { visuals.weak_text_color() };
            painter.circle_filled(at, 5.0, color);
        }
    };
    let font = FontId::proportional(13.0);
    if second.is_empty() {
        let mut x = rect.left() + 12.0;
        if connected.is_some() {
            dot(Pos2::new(rect.left() + 14.0, rect.center().y));
            x += 14.0;
        }
        painter.text(
            Pos2::new(x, rect.center().y),
            Align2::LEFT_CENTER,
            first,
            font,
            visuals.text_color(),
        );
        return;
    }
    let name_at = rect.center() - Vec2::new(0.0, 9.0);
    let name = painter.text(
        name_at,
        Align2::CENTER_CENTER,
        first,
        FontId::proportional(14.0),
        visuals.strong_text_color(),
    );
    dot(Pos2::new(name.left() - 11.0, name_at.y));
    painter.text(
        rect.center() + Vec2::new(0.0, 11.0),
        Align2::CENTER_CENTER,
        second,
        font,
        visuals.weak_text_color(),
    );
}

fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.fonts_mut(|f| {
        f.layout_no_wrap(text.to_string(), FontId::proportional(13.0), Color32::WHITE)
            .size()
            .x
    })
}

fn capital(word: &str) -> String {
    let mut c = word.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed;
    impl Store for Fixed {
        fn load(&mut self) -> Result<Model, String> {
            unreachable!()
        }
        fn save(&mut self, _: &Sides) -> Result<(), String> {
            Ok(())
        }
    }

    fn app() -> Arrange {
        let computers = ["A", "B", "C"]
            .map(|n| Computer {
                name: n.into(),
                connected: None,
            })
            .to_vec();
        Arrange {
            model: Model {
                computers,
                sides: [None; 4],
            },
            saved: [None; 4],
            store: Box::new(Fixed),
            message: None,
            dragging: None,
        }
    }

    #[test]
    fn placing_moving_swapping_and_removing() {
        let mut a = app();
        a.place(0, Some(Side::Left));
        assert_eq!(a.model.sides[0], Some((0, Half::Bottom)));
        a.place(1, Some(Side::Top));
        assert_eq!(a.model.sides[2], Some((1, Half::Right)));
        // Moving A onto B's side swaps them.
        a.model.sides[0] = Some((0, Half::Top));
        a.place(0, Some(Side::Top));
        assert_eq!(
            a.model.sides[2],
            Some((0, Half::Right)),
            "keeps the side's half"
        );
        assert_eq!(a.model.sides[0], Some((1, Half::Bottom)));
        a.place(0, None);
        assert_eq!(a.model.sides[2], None);
        assert_eq!(a.side_of(1), Some(Side::Left));
    }
}
