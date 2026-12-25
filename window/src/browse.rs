//! The list of files itself: as details, tiles or icons, and the preview of
//! the one that is chosen.

use crate::app::{Action, App, Choice, Pick, menu, shorten};
use crate::art::{Art, Want};
use crate::changesview::{Changing, Wish, offers};
use crate::open;
use crate::player;
use crate::saved::{DENSITIES, Density, SHAPES, Shape};
use crate::theme::{self, CARD, CREAM, DIM, FOAM, LAMP, LINE, MURK};
use drabscan::clock as when;
use drabscan::media::{FileKind, kind_from_name};
use drabscan::search::{Hit, Order};
use drabscan::text::{number, printable, size};
use drabscan::volumes::{Volumes, is_inside};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Key, Modifiers, Rect, Response, RichText, Role,
    Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use std::collections::BTreeSet;
use std::time::Duration;

/// The file types whose first lines are worth showing.
const TEXT: &str = "txt md log csv json xml yaml yml toml ini cfg conf rs py js ts html htm css \
    ps1 psm1 bat cmd sh c h cpp hpp cs java go srt vtt edl";
const PICTURES: &str = "jpg jpeg png tif tiff gif bmp webp heic psd dpx exr cr2 cr3 nef arw dng \
    mov mp4 mxf m4v mkv avi mpg mpeg mts m2ts ts webm wmv flv r3d braw qt 3gp vob dv m2v pdf";

/// A hit as the list words it.
struct Told<'a> {
    hit: &'a Hit,
    name: String,
    folder: String,
    extension: String,
}

impl<'a> Told<'a> {
    fn of(hit: &'a Hit) -> Told<'a> {
        let path = printable(&hit.path);
        let cut = path.trim_end_matches(['/', '\\']).rfind(['/', '\\']);
        let (folder, name) = match cut {
            Some(at) => (path[..at].to_string(), path[at + 1..].to_string()),
            None => (String::new(), path.clone()),
        };
        let extension = match name.rsplit_once('.') {
            Some((stem, end)) if hit.size.is_some() && !stem.is_empty() => end.to_lowercase(),
            _ => String::new(),
        };
        Told { hit, name, folder, extension }
    }

    fn is_folder(&self) -> bool {
        self.hit.size.is_none()
    }

    fn bytes(&self) -> String {
        self.hit.size.or(self.hit.holds).map_or(String::new(), size)
    }

    fn kind(&self) -> String {
        if self.is_folder() {
            "Folder".into()
        } else if self.extension.is_empty() {
            "File".into()
        } else {
            format!("{} file", self.extension.to_uppercase())
        }
    }

    fn spoken(&self) -> String {
        let when = when::file(self.hit.modified);
        format!("{}, {}, {}, {when}, {}", self.name, self.bytes(), self.kind(), self.folder)
    }
}

/// What was a network drive when scanned, and what is one now.
struct Networks {
    roots: Vec<Vec<u8>>,
    volumes: Volumes,
}

/// Whether an item is on a network drive, as far as the window knows. The
/// thread that reads asks the system once more.
fn far(told: &Told, networks: &Networks) -> bool {
    networks.roots.iter().any(|root| is_inside(&told.hit.path, root))
        || open::system_path(&told.hit.path).is_some_and(|p| networks.volumes.is_network(&p))
}

/// Whether the item has an icon of its own rather than the one for its kind.
/// A Mac app is a folder that carries one.
fn carries_own_icon(name: &str, extension: &str, folder: bool, mac: bool) -> bool {
    if folder {
        mac && name.to_ascii_lowercase().ends_with(".app")
    } else {
        matches!(extension, "exe" | "ico")
    }
}

/// The icon for a hit, or a plain drawing of one while there is none.
fn icon(ui: &Ui, art: &mut Art, told: &Told, rect: Rect, networks: &Networks) {
    // Shortcuts are left to the system's plain icon: theirs may point anywhere.
    let mac = cfg!(target_os = "macos");
    let own = carries_own_icon(&told.name, &told.extension, told.is_folder(), mac)
        && !far(told, networks);
    let mut texture = None;
    if own && let Some(path) = open::system_path(&told.hit.path) {
        texture = art.picture(&Want::Own(path));
    }
    let kind = Want::Kind { extension: told.extension.clone(), folder: told.is_folder() };
    let texture = texture.or_else(|| art.picture(&kind));
    match texture {
        Some(texture) => fitted(ui, &texture, rect),
        None => drawn(ui, told, rect),
    }
}

fn fitted(ui: &Ui, texture: &egui::TextureHandle, rect: Rect) {
    let given = texture.resolution_vec2();
    let scale = (rect.width() / given.x).min(rect.height() / given.y);
    let shown = Rect::from_center_size(rect.center(), given * scale);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(texture.id(), shown, whole, Color32::WHITE);
}

/// A folder or a sheet of paper, for systems that hand out no icons.
fn drawn(ui: &Ui, told: &Told, rect: Rect) {
    let painter = ui.painter();
    let side = rect.width().min(rect.height());
    if told.is_folder() {
        let inner = Rect::from_center_size(rect.center(), vec2(side * 0.82, side * 0.62));
        let tab = Rect::from_min_size(
            inner.min - vec2(0.0, side * 0.1),
            vec2(inner.width() * 0.45, side * 0.2),
        );
        painter.rect_filled(tab, CornerRadius::same(2), LAMP);
        painter.rect_filled(inner, CornerRadius::same(2), LAMP);
    } else {
        let sheet = Rect::from_center_size(rect.center(), vec2(side * 0.66, side * 0.86));
        painter.rect_stroke(
            sheet,
            CornerRadius::same(2),
            Stroke::new(1.0, FOAM),
            StrokeKind::Inside,
        );
        if side > 28.0 {
            let font = FontId::monospace(side * 0.18);
            let short: String = told.extension.chars().take(4).collect();
            painter.text(sheet.center(), Align2::CENTER_CENTER, short.to_uppercase(), font, FOAM);
        }
    }
}

/// One line of text, cut off with dots where it does not fit.
fn line(ui: &Ui, rect: Rect, text: &str, font: FontId, colour: Color32, right: bool) {
    if rect.width() < 12.0 {
        return;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = ui.painter().layout_job(job);
    let x = if right { rect.right() - galley.size().x } else { rect.left() };
    let at = pos2(x, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, colour);
}

struct Columns {
    name: f32,
    folder: f32,
    size: f32,
    modified: f32,
    kind: f32,
}

impl Columns {
    /// Narrow lists drop the folder and the type first.
    fn fitting(width: f32) -> Columns {
        let (size, modified) = (82.0, 122.0);
        let kind = if width > 760.0 { 150.0 } else { 0.0 };
        let rest = (width - size - modified - kind).max(120.0);
        let folder = if width > 520.0 { rest * 0.52 } else { 0.0 };
        Columns { name: rest - folder, folder, size, modified, kind }
    }

    /// Each column's place in a row, with a little air on both sides.
    fn cut(&self, row: Rect) -> [Rect; 5] {
        let mut left = row.left();
        [self.name, self.folder, self.size, self.modified, self.kind].map(|width| {
            let cell = Rect::from_min_size(pos2(left, row.top()), vec2(width, row.height()));
            left += width;
            cell.shrink2(vec2(6.0, 0.0))
        })
    }
}

fn back(ui: &Ui, rect: Rect, response: &Response, chosen: bool, striped: bool) {
    let colour = if chosen {
        Some(MURK)
    } else if response.hovered() || response.context_menu_opened() {
        Some(CARD.lerp_to_gamma(MURK, 0.6))
    } else {
        striped.then_some(CARD.gamma_multiply(0.55))
    };
    if let Some(colour) = colour {
        ui.painter().rect_filled(rect, CornerRadius::same(4), colour);
    }
    if chosen {
        let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
        ui.painter().rect_filled(bar, CornerRadius::same(2), LAMP);
    }
}

/// What a double click or Enter does: a folder is listed, a file shown in its
/// folder.
fn enter(path: &[u8], folder: bool) -> Action {
    if folder {
        Action::List(Box::new(Pick::Folder(path.to_vec())))
    } else {
        Action::Reveal(path.to_vec(), false)
    }
}

/// The box that a name is typed in.
pub(crate) fn search_box() -> egui::Id {
    egui::Id::unique("search box")
}

/// Scrolls until row `bring` is in view. `ui` starts at row `first`.
fn bring_into_view(ui: &Ui, bring: Option<usize>, first: usize, height: f32) {
    let Some(row) = bring else { return };
    let step = height + ui.spacing().item_spacing.y;
    let top = ui.max_rect().top() + (row as f32 - first as f32) * step;
    let line = Rect::from_min_size(pos2(ui.max_rect().left(), top), vec2(1.0, height));
    ui.scroll_to_rect_animation(line, None, egui::style::ScrollAnimation::none());
}

/// What a click on an item does, whatever shape it is drawn in.
fn answer(response: Response, told: &Told, chosen: &Chosen, actions: &mut Vec<Action>) {
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, told.spoken()));
    let place = Some((told.hit.path.clone(), told.is_folder()));
    let among = chosen.marked.contains(&told.hit.path);
    if response.clicked() {
        let held = response.ctx.input(|i| i.modifiers);
        let choice = match (held.shift, held.command) {
            (true, _) => Choice::Range,
            (_, true) => Choice::Toggle,
            _ => Choice::Only,
        };
        actions.push(Action::Choose(told.hit.path.clone(), choice));
    } else if response.secondary_clicked() && !among {
        // A right-click on one of several chosen is about all of them.
        actions.push(Action::Choose(told.hit.path.clone(), Choice::Only));
    }
    if response.double_clicked() {
        actions.push(enter(&told.hit.path, told.is_folder()));
    }
    let tip = format!("{}\n{}", told.name, told.folder);
    let response = response.on_hover_text(tip);
    response.context_menu(|ui| {
        if player::plays(told.hit) && ui.button("Play").clicked() {
            actions.push(Action::Play(told.hit.path.clone()));
            ui.close();
        }
        menu(ui, &told.name, &place, true, actions);
        ui.separator();
        let many = if among { chosen.marked.len() } else { 1 };
        let free = !chosen.changing.busy() && !chosen.changing.is_gone(&told.hit.path);
        offers(ui, many, free, |wish| actions.push(Action::Change(wish)));
    });
}

/// What is chosen, and what has been changed since the scan.
struct Chosen<'a> {
    marked: &'a BTreeSet<Vec<u8>>,
    changing: &'a Changing,
}

impl Chosen<'_> {
    /// The colour of a name: dim once it is no longer there.
    fn colour(&self, told: &Told) -> Color32 {
        if self.changing.is_gone(&told.hit.path) { DIM.gamma_multiply(0.6) } else { CREAM }
    }
}

impl App {
    /// The bar over the list: how many, how they are shown and how tightly.
    pub(crate) fn toolbar(&mut self, ui: &mut Ui, note: &str) {
        let before = self.looks;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(note).color(DIM));
            ui.add_space(8.0);
            for (shape, name) in SHAPES {
                ui.selectable_value(&mut self.looks.shape, shape, name);
            }
            ui.separator();
            let now = DENSITIES.iter().find(|d| d.0 == self.looks.density).map_or("", |d| d.1);
            egui::ComboBox::from_id_salt("density").selected_text(now).width(80.0).show_ui(
                ui,
                |ui| {
                    for (density, name) in DENSITIES {
                        ui.selectable_value(&mut self.looks.density, density, name);
                    }
                },
            );
            ui.toggle_value(&mut self.looks.preview, "Preview");
        });
        if self.looks != before {
            self.keep_looks();
        }
    }

    pub(crate) fn browse(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        // The preview sits beside a wide list and under a narrow one.
        if self.looks.preview
            && let Some(hit) = self.chosen_hit()
        {
            if ui.available_width() > 780.0 {
                egui::Panel::right("preview")
                    .default_size(320.0)
                    .size_range(220.0..=640.0)
                    .show(ui, |ui| self.preview(ui, &hit, actions));
            } else {
                egui::Panel::bottom("preview under")
                    .default_size(240.0)
                    .size_range(120.0..=520.0)
                    .show(ui, |ui| self.preview(ui, &hit, actions));
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::new()).show(ui, |ui| {
            match self.looks.shape {
                Shape::Details => self.details(ui, actions),
                Shape::Tiles | Shape::Icons => self.grid(ui, actions),
            }
        });
    }

    /// Moves the choice by the arrow keys. Down from no choice is the first line.
    fn step(&mut self, by: isize) {
        let Some(found) = &self.found else { return };
        let Some(last) = found.hits.len().checked_sub(1) else { return };
        let now = self.chosen.as_ref().and_then(|c| found.hits.iter().position(|h| &h.path == c));
        let next = match now.map(|at| at.checked_add_signed(by)) {
            None => 0,
            // From the top row of a grid there is no way up.
            Some(None) => now.unwrap_or(0),
            Some(Some(next)) => next.min(last),
        };
        let next_path = found.hits[next].path.clone();
        self.marked = BTreeSet::from([next_path.clone()]);
        self.chosen = Some(next_path);
        self.bring = Some(next);
        self.moved = Some(self.back.ctx.input(|i| i.time));
        self.clicked = None;
    }

    /// Takes over a click on an item.
    pub(crate) fn choose(&mut self, path: Vec<u8>, choice: Choice) {
        self.moved = None;
        self.clicked = Some(path.clone());
        let hits = || self.found.iter().flat_map(|f| f.hits.iter().map(|h| &h.path));
        match choice {
            Choice::Only => self.marked = BTreeSet::from([path.clone()]),
            Choice::Toggle => {
                if self.marked.remove(&path) {
                    // The preview goes on to one that is still chosen.
                    self.chosen = self.marked.first().cloned();
                    return;
                }
                self.marked.insert(path.clone());
            }
            Choice::Range => {
                let from = self.chosen.as_ref().and_then(|c| hits().position(|h| h == c));
                let to = hits().position(|h| *h == path);
                if let (Some(from), Some(to)) = (from, to) {
                    let (first, last) = (from.min(to), from.max(to));
                    // The one it started from stays, for the next such click.
                    self.marked = hits().skip(first).take(last - first + 1).cloned().collect();
                    return;
                }
                self.marked = BTreeSet::from([path.clone()]);
            }
        }
        self.chosen = Some(path);
    }

    /// The keys of the list. Another box that is being typed in keeps its keys.
    pub(crate) fn keys(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let focused = ui.memory(|m| m.focused());
        let typing = focused == Some(search_box());
        if !(typing || focused.is_none()) || egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(Modifiers::ALT, Key::ArrowUp) {
            actions.push(Action::Up);
            return;
        }
        // While a name is typed, Delete is for its letters.
        if !typing && !self.marked.is_empty() {
            // Command and Backspace is what a Mac uses.
            if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::COMMAND, Key::Backspace)
            {
                actions.push(Action::Change(Wish::Trash));
            }
            if pressed(Modifiers::NONE, Key::F2) {
                actions.push(Action::Change(Wish::Rename));
            }
        }
        let across = self.across as isize;
        let mut by = Vec::new();
        for (key, step) in [(Key::ArrowDown, across), (Key::ArrowUp, -across)] {
            if pressed(Modifiers::NONE, key) {
                by.push(step);
            }
        }
        // In the search box these two move the cursor.
        if across > 1 && !typing {
            for (key, step) in [(Key::ArrowRight, 1), (Key::ArrowLeft, -1)] {
                if pressed(Modifiers::NONE, key) {
                    by.push(step);
                }
            }
        }
        let chosen = self.chosen_hit();
        if let Some(hit) = &chosen
            && pressed(Modifiers::NONE, Key::Enter)
        {
            actions.push(enter(&hit.path, hit.size.is_none()));
        }
        for step in by {
            self.step(step);
        }
    }

    /// Whether the chosen item itself was clicked. After a click that chooses
    /// several, or unticks one, the preview can be on another.
    fn was_clicked(&self) -> bool {
        self.chosen.is_some() && self.chosen == self.clicked
    }

    /// Whether the preview may read the chosen file. One on a network drive is
    /// read only after a click on it. With the keys, one on this computer is
    /// read when they have rested on it for a moment.
    fn may_read(&self, ui: &Ui, far: bool) -> bool {
        if far {
            return self.was_clicked();
        }
        const REST: f64 = 0.3;
        let since = self.moved.map_or(REST, |moved| ui.input(|i| i.time) - moved);
        if since < REST {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(REST - since));
        }
        since >= REST
    }

    fn chosen_hit(&self) -> Option<Hit> {
        let chosen = self.chosen.as_ref()?;
        self.found.as_ref()?.hits.iter().find(|h| &h.path == chosen).cloned()
    }

    fn details(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let (height, side) = match self.looks.density {
            Density::Compact => (21.0, 16.0),
            Density::Normal => (28.0, 20.0),
            Density::Roomy => (42.0, 32.0),
        };
        // Room for the scroll bar is kept out of the columns.
        let width = ui.available_width() - 14.0;
        let columns = Columns::fitting(width);
        let (head, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
        let cells = columns.cut(head);
        let heads = [
            ("Name", Some((Order::Name, Order::NameBack))),
            ("In folder", None),
            ("Size", Some((Order::Largest, Order::Smallest))),
            ("Modified", Some((Order::Newest, Order::Oldest))),
            ("Type", None),
        ];
        for ((title, orders), cell) in heads.into_iter().zip(cells) {
            if cell.width() < 12.0 {
                continue;
            }
            let response = ui.interact(cell, ui.scope_id().with(title), Sense::click());
            let mut words = title.to_string();
            if let Some((first, second)) = orders {
                if self.order == first {
                    words.push_str("  ↓");
                } else if self.order == second {
                    words.push_str("  ↑");
                }
                if response.clicked() {
                    let next = if self.order == first { second } else { first };
                    actions.push(Action::Order(next));
                }
            }
            let colour = if response.hovered() && orders.is_some() { CREAM } else { DIM };
            line(ui, cell, &words, FontId::proportional(11.5), colour, title == "Size");
        }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, LINE));

        let networks = self.networks();
        self.across = 1;
        let bring = self.bring.take();
        let Some(found) = &self.found else { return };
        let art = &mut self.art;
        let chosen = Chosen { marked: &self.marked, changing: &self.changing };
        let body = FontId::proportional(13.0);
        let small = FontId::monospace(11.5);
        egui::ScrollArea::vertical().id_salt("details").auto_shrink(false).show_rows(
            ui,
            height,
            found.hits.len(),
            |ui, shown| {
                bring_into_view(ui, bring, shown.start, height);
                for at in shown {
                    let told = Told::of(&found.hits[at]);
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(width, height), Sense::click());
                    back(ui, rect, &response, chosen.marked.contains(&told.hit.path), at % 2 == 1);
                    let [name, folder, bytes, modified, kind] = columns.cut(rect);
                    let spot = Rect::from_min_size(
                        pos2(name.left(), rect.center().y - side / 2.0),
                        vec2(side, side),
                    );
                    icon(ui, art, &told, spot, &networks);
                    let words = name.with_min_x(spot.right() + 8.0);
                    line(ui, words, &told.name, body.clone(), chosen.colour(&told), false);
                    let fits = (folder.width() / 6.4) as usize;
                    let place = shorten(&told.folder, fits);
                    line(ui, folder, &place, FontId::proportional(12.0), DIM, false);
                    line(ui, bytes, &told.bytes(), small.clone(), FOAM, true);
                    let when = when::file(told.hit.modified);
                    line(ui, modified, &when, small.clone(), DIM, false);
                    let mut about = told.kind();
                    if !told.hit.codec.is_empty() && !told.hit.codec.starts_with("Other:") {
                        about = format!("{about} · {}", told.hit.codec);
                    }
                    line(ui, kind, &about, FontId::proportional(12.0), DIM, false);
                    answer(response, &told, &chosen, actions);
                }
            },
        );
    }

    fn grid(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let tiles = self.looks.shape == Shape::Tiles;
        let scale: f32 = match self.looks.density {
            Density::Compact => 0.8,
            Density::Normal => 1.0,
            Density::Roomy => 1.5,
        };
        let cell =
            if tiles { vec2(280.0, 62.0 * scale) } else { vec2(108.0 * scale, 118.0 * scale) };
        let networks = self.networks();
        let Some(found) = &self.found else { return };
        let width = ui.available_width() - 14.0;
        let across = ((width / (cell.x + 6.0)) as usize).max(1);
        let cell = vec2(width / across as f32 - 6.0, cell.y);
        self.across = across;
        let bring = self.bring.take().map(|at| at / across);
        let art = &mut self.art;
        let chosen = Chosen { marked: &self.marked, changing: &self.changing };
        egui::ScrollArea::vertical()
            .id_salt(if tiles { "tiles" } else { "icons" })
            .auto_shrink(false)
            .show_rows(ui, cell.y, found.hits.len().div_ceil(across), |ui, rows| {
                bring_into_view(ui, bring, rows.start, cell.y);
                for row in rows {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let from = row * across;
                        let to = (from + across).min(found.hits.len());
                        for hit in &found.hits[from..to] {
                            let told = Told::of(hit);
                            let (rect, response) = ui.allocate_exact_size(cell, Sense::click());
                            back(ui, rect, &response, chosen.marked.contains(&hit.path), false);
                            let side =
                                if tiles { rect.height() - 14.0 } else { rect.height() - 46.0 };
                            let spot = if tiles {
                                Rect::from_min_size(rect.min + vec2(8.0, 7.0), vec2(side, side))
                            } else {
                                Rect::from_center_size(
                                    pos2(rect.center().x, rect.top() + 8.0 + side / 2.0),
                                    vec2(side, side),
                                )
                            };
                            thumbnail(ui, art, &told, spot, &networks);
                            if tiles {
                                let words =
                                    rect.with_min_x(spot.right() + 10.0).shrink2(vec2(4.0, 0.0));
                                let top = words.with_max_y(rect.center().y + 2.0);
                                let low = words.with_min_y(rect.center().y - 2.0);
                                let font = FontId::proportional(13.0);
                                line(ui, top, &told.name, font, chosen.colour(&told), false);
                                let about = format!("{} · {}", told.bytes(), told.kind());
                                line(ui, low, &about, FontId::proportional(11.5), DIM, false);
                            } else {
                                let name = Rect::from_min_max(
                                    pos2(rect.left() + 4.0, spot.bottom() + 4.0),
                                    pos2(rect.right() - 4.0, rect.bottom() - 2.0),
                                );
                                two_lines(ui, name, &told.name, chosen.colour(&told));
                            }
                            answer(response, &told, &chosen, actions);
                        }
                    });
                }
            });
    }

    fn networks(&self) -> Networks {
        let scans = self.data.iter().flat_map(|d| d.scans.iter());
        let roots = scans.filter(|s| s.network).map(|s| s.root.clone()).collect();
        let volumes = self.data.as_ref().map(|d| d.volumes.clone()).unwrap_or_default();
        Networks { roots, volumes }
    }

    fn preview(&mut self, ui: &mut Ui, hit: &Hit, actions: &mut Vec<Action>) {
        let told = Told::of(hit);
        let networks = self.networks();
        let clicked = self.was_clicked();
        let read = self.may_read(ui, far(&told, &networks));
        egui::ScrollArea::vertical().id_salt("preview scroll").auto_shrink(false).show(ui, |ui| {
            let width = ui.available_width();
            let height = if ui.available_height() > 420.0 { 220.0 } else { 120.0 };
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(8), theme::DEEP);
            // Choosing a file is asking to see it, so a network drive is read too.
            let path = open::system_path(&hit.path).filter(|_| read && !told.is_folder());
            // The words first: they take a moment, and a picture can take seconds.
            let media = kind_from_name(told.name.as_bytes()) == FileKind::NeedsProbe;
            let details = path.clone().filter(|_| media).and_then(|path| {
                let details = self.art.details(&Want::Details(path, clicked))?;
                Some(details.lines())
            });
            let drawing = path
                .filter(|_| has(PICTURES, &told.extension))
                .map(|path| Want::Picture(path, clicked));
            match drawing.as_ref().and_then(|want| self.art.picture(want)) {
                Some(texture) => fitted(ui, &texture, rect.shrink(6.0)),
                None => {
                    let spot = Rect::from_center_size(rect.center(), vec2(72.0, 72.0));
                    icon(ui, &mut self.art, &told, spot, &networks);
                }
            }
            ui.add(egui::Label::new(RichText::new(&told.name).size(15.0).strong()).wrap());
            let mut facts = vec![("Type", told.kind())];
            facts.push((if told.is_folder() { "Holds" } else { "Size" }, told.bytes()));
            if let Some(exact) = hit.size.or(hit.holds) {
                facts.push(("Bytes", number(exact)));
            }
            facts.push(("Length", crate::work::less_room(hit).unwrap_or_default()));
            facts.push(("Modified", when::file(hit.modified)));
            facts.push(("In folder", told.folder.clone()));
            grid_of(ui, "facts", &facts);
            ui.horizontal_wrapped(|ui| {
                let words = if told.is_folder() { "Open folder" } else { "Show in folder" };
                if ui.button(words).clicked() {
                    actions.push(Action::Reveal(hit.path.clone(), told.is_folder()));
                }
                if told.is_folder() && ui.button("List its files").clicked() {
                    actions.push(Action::List(Box::new(Pick::Folder(hit.path.clone()))));
                }
                if ui.button("Copy path").clicked() {
                    actions.push(Action::Copy(printable(&hit.path)));
                }
                if player::plays(hit) && ui.button("Play").clicked() {
                    actions.push(Action::Play(hit.path.clone()));
                }
            });
            // Under the buttons, which would move away from a click if this came
            // above them. Until it is read, the codec is what the scan found.
            let details = details.unwrap_or_else(|| vec![("Codec", hit.codec.clone())]);
            if details.iter().any(|line| !line.1.is_empty()) {
                ui.separator();
                grid_of(ui, "details", &details);
            }
            if drawing.is_some_and(|want| self.art.needs_ffmpeg(&want)) {
                let words = "Your system cannot draw this kind of video. drabscan can, once \
                             FFmpeg is installed and drabscan is opened again.";
                ui.label(RichText::new(words).color(DIM).small());
            }
            if !read && far(&told, &networks) && !told.is_folder() {
                let words = "On a network drive. Click the file to see a preview.";
                ui.label(RichText::new(words).color(DIM).small());
            }
            if read
                && !told.is_folder()
                && has(TEXT, &told.extension)
                && let Some(path) = open::system_path(&hit.path)
                && let Some(start) = self.art.text(&Want::Text(path, clicked))
            {
                ui.separator();
                let start: String = start.lines().take(60).collect::<Vec<_>>().join("\n");
                ui.add(egui::Label::new(RichText::new(start).monospace().size(11.0)).wrap());
            }
        });
    }
}

/// Names and values, one pair to a line. Those without a value are left out.
fn grid_of(ui: &mut Ui, id: &str, facts: &[(&str, String)]) {
    egui::Grid::new(id).num_columns(2).spacing(vec2(10.0, 3.0)).show(ui, |ui| {
        for (name, value) in facts.iter().filter(|f| !f.1.is_empty()) {
            ui.label(RichText::new(*name).color(DIM).small());
            ui.add(egui::Label::new(RichText::new(value).small()).wrap());
            ui.end_row();
        }
    });
}

fn has(list: &str, extension: &str) -> bool {
    !extension.is_empty() && list.split_whitespace().any(|e| e == extension)
}

/// A picture of the file where there is one to be had quickly, else its icon.
fn thumbnail(ui: &Ui, art: &mut Art, told: &Told, rect: Rect, networks: &Networks) {
    // A grid would read hundreds of files, which a network drive is spared.
    if !far(told, networks)
        && !told.is_folder()
        && has(PICTURES, &told.extension)
        && let Some(path) = open::system_path(&told.hit.path)
        && let Some(texture) = art.picture(&Want::Thumbnail(path))
    {
        fitted(ui, &texture, rect);
        return;
    }
    icon(ui, art, told, rect, networks);
}

fn two_lines(ui: &Ui, rect: Rect, name: &str, colour: Color32) {
    let mut job = egui::text::LayoutJob::simple(
        name.into(),
        FontId::proportional(12.0),
        colour,
        rect.width(),
    );
    job.wrap.max_rows = 2;
    job.wrap.break_anywhere = true;
    job.halign = egui::Align::Center;
    let galley = ui.painter().layout_job(job);
    ui.painter_at(rect).galley(pos2(rect.center().x, rect.top()), galley, colour);
}

#[cfg(test)]
mod tests {
    use super::carries_own_icon;

    #[test]
    fn programs_and_mac_apps_show_the_icon_they_carry() {
        assert!(carries_own_icon("setup.exe", "exe", false, false));
        assert!(carries_own_icon("mark.ico", "ico", false, false));
        assert!(carries_own_icon("Paint.app", "", true, true));
        assert!(carries_own_icon("Paint.APP", "", true, true));
        // Only a Mac has such bundles, and a plain file or folder is not one.
        assert!(!carries_own_icon("Paint.app", "", true, false));
        assert!(!carries_own_icon("Paint.app", "app", false, true));
        assert!(!carries_own_icon("Films", "", true, true));
        assert!(!carries_own_icon("a.mov", "mov", false, true));
    }
}
