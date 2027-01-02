use egui::emath::GuiRounding;
use egui::epaint::{Mesh, Shape};
use egui::{AsIdSalt, Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Ui, Vec2};

use super::line_cutting::cut_lines;
use super::{AskedWords, LauncherPictures, Paragraph, Side, Words, turned};
use crate::launcher::look::{LauncherLook, Lettering, LookColour, LookShape};

/// Corners of the two triangles of a box, whose own corners are told around it.
const BOX_TRIANGLES: [u32; 6] = [0, 1, 2, 0, 2, 3];
/// The whole of a picture.
const WHOLE: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
/// Pixels over which the side of a shape goes away.
const SMOOTH_PIXELS: f32 = 1.0;

/// Draws what comes before the game, in units that are counted from the upper left corner of the window.
#[derive(Clone, Copy)]
pub struct Brush<'a> {
    ui: &'a Ui,
    /// How it is drawn.
    pub look: &'a LauncherLook,
    pictures: &'a LauncherPictures,
    /// Points of a unit.
    scale: f32,
    /// How much of what is behind is hidden, from 0 to 1.
    opacity: f32,
    /// How far from its place everything is.
    shift: Vec2,
}

impl<'a> Brush<'a> {
    /// Draws on a whole window.
    pub fn new(ui: &'a Ui, look: &'a LauncherLook, pictures: &'a LauncherPictures) -> Self {
        let room = ui.ctx().content_rect().size();
        let [least_width, least_height] = look.sizes.least;
        Self {
            ui,
            look,
            pictures,
            scale: (room.x / least_width).min(room.y / least_height),
            opacity: 1.0,
            shift: Vec2::ZERO,
        }
    }

    /// Lets what is behind be seen.
    pub const fn faded(self, opacity: f32) -> Self {
        Self { opacity, ..self }
    }

    /// Puts everything farther.
    pub const fn moved(self, shift: Vec2) -> Self {
        Self { shift, ..self }
    }

    /// The whole window.
    pub fn window(&self) -> Rect {
        let room = self.ui.ctx().content_rect().size();
        Rect::from_min_size(Pos2::ZERO, room / self.scale)
    }

    /// Fills a box whose corners are round.
    pub fn fill(&self, area: Rect, round: f32, colour: LookColour) {
        let round = CornerRadius::same((round * self.scale).round() as u8);
        self.painter().rect_filled(self.points(area), round, colour);
    }

    /// Fills a box whose corners are as round as they can be.
    pub fn fill_round(&self, area: Rect, colour: LookColour) {
        self.fill(area, area.size().min_elem(), colour);
    }

    /// Fills a box whose colour changes from its top to its bottom.
    pub fn fade(&self, area: Rect, top: LookColour, bottom: LookColour) {
        let area = self.points(area);
        let mut mesh = Mesh::default();
        for (corner, colour) in [
            (area.left_top(), top),
            (area.right_top(), top),
            (area.right_bottom(), bottom),
            (area.left_bottom(), bottom),
        ] {
            mesh.colored_vertex(corner, colour.into());
        }
        mesh.indices = BOX_TRIANGLES.to_vec();
        self.painter().add(Shape::mesh(mesh));
    }

    /// Draws a shape around a place, turned by some degrees.
    pub fn shape(&self, shape: &LookShape, place: Pos2, radius: f32, angle: f32, colour: LookColour) {
        let (sine, cosine) = angle.to_radians().sin_cos();
        let turned = |corner: Vec2| {
            Vec2::new(
                corner.x * cosine + corner.y * sine,
                corner.y * cosine - corner.x * sine,
            )
        };
        let painter = self.painter();
        let middle = self.point(place);
        let smooth = SMOOTH_PIXELS / painter.pixels_per_point() / 2.0;
        let mut mesh = Mesh::default();
        for (corner, outward) in shape.corners.iter().zip(&shape.outward) {
            let place = middle + turned(*corner) * radius * self.scale;
            let aside = turned(*outward) * smooth;
            mesh.colored_vertex(place - aside, colour.into());
            mesh.colored_vertex(place + aside, Color32::TRANSPARENT);
        }
        // Each corner has one place inside and another one outside.
        let inside = |corner: u32| corner * 2;
        let outside = |corner: u32| corner * 2 + 1;
        mesh.indices = shape.triangles.iter().copied().map(inside).collect();
        for [first, second] in &shape.rim {
            let corners = [inside(*first), inside(*second), outside(*second), outside(*first)];
            mesh.indices
                .extend(BOX_TRIANGLES.map(|corner| corners[corner as usize]));
        }
        painter.add(Shape::mesh(mesh));
    }

    /// Draws the name of the game in a box.
    pub fn logo(&self, area: Rect) {
        let logo = self.pictures.logo(self.ui.ctx(), &self.look.logo);
        self.painter()
            .image(logo.id(), self.points(area), WHOLE, Color32::WHITE);
    }

    /// Writes some words in capitals, and tells how wide they are.
    pub fn write(&self, words: Words) -> f32 {
        let text = words.text.to_uppercase();
        self.write_fitted(Words { text: &text, ..words })
    }

    /// Fits a file name or disc title without changing its case.
    pub fn write_fitted(&self, words: Words) -> f32 {
        let width = self.exact_width(words.text, words.lettering);
        let share = (words.most / width).min(1.0);
        self.put(words, share);
        width * share
    }

    /// How wide some words are in capitals.
    pub fn width(&self, text: &str, lettering: &Lettering) -> f32 {
        self.exact_width(&text.to_uppercase(), lettering)
    }

    /// Height of the capitals of some words.
    pub fn height(&self, lettering: &Lettering) -> f32 {
        let definition = self.look.letterings.get(&lettering.style);
        definition.map_or(0.0, |definition| definition.height * lettering.size)
    }

    /// Cuts some words into lines.
    pub fn cut(&self, paragraph: Paragraph) -> Vec<String> {
        cut_lines(paragraph.text, paragraph.rows, |line| {
            self.exact_width(line, paragraph.lettering) <= paragraph.width
        })
    }

    /// Writes some words as they are.
    pub fn write_exactly(&self, words: Words) {
        self.put(words, 1.0);
    }

    /// A box the mouse can be on, by the name of what it is.
    pub fn zone(&self, area: Rect, name: impl AsIdSalt) -> Response {
        self.ui
            .interact(self.points(area), self.ui.scope_id().with(name), Sense::CLICK)
    }

    /// A value that goes to another one little by little, by the name of what has it.
    pub fn eased(&self, name: impl AsIdSalt, value: f32, seconds: f32) -> f32 {
        let id = self.ui.scope_id().with(name);
        self.ui.ctx().animate_value_with_time(id, value, seconds)
    }

    /// The angle now of something that turns by some degrees at each tick.
    pub fn turned(&self, first: f32, turn: f32) -> f32 {
        turned(first, turn, self.ui.input(|input| input.time))
    }

    fn painter(&self) -> Painter {
        let mut painter = self.ui.painter().clone();
        painter.multiply_opacity(self.opacity);
        painter
    }

    fn points(&self, area: Rect) -> Rect {
        Rect::from_min_max(self.point(area.min), self.point(area.max))
    }

    fn point(&self, place: Pos2) -> Pos2 {
        (place + self.shift) * self.scale
    }

    fn put(&self, words: Words, share: f32) {
        let Some(asked) = self.asked(words, share) else {
            return;
        };
        let Some(picture) = self.pictures.words(self.ui.ctx(), asked) else {
            return;
        };
        let painter = self.painter();
        let pixels = painter.pixels_per_point();
        let size = picture.resolution_vec2() / pixels;
        let across = match words.side {
            Side::After => 0.0,
            Side::Around => size.x / 2.0,
            Side::Before => size.x,
        };
        // Letters whose pixels are those of the window are the sharpest.
        let corner = self.point(words.place) - Vec2::new(across, size.y / 2.0);
        let area = Rect::from_min_size(corner.round_to_pixels(pixels), size);
        painter.image(picture.id(), area, WHOLE, Color32::WHITE);
    }

    fn exact_width(&self, text: &str, lettering: &Lettering) -> f32 {
        let words = Words {
            text,
            place: Pos2::ZERO,
            side: Side::After,
            lettering,
            colour: self.look.window.colours.light,
            most: f32::INFINITY,
        };
        let pixels = self.asked(words, 1.0).map(|asked| self.pictures.width(asked));
        pixels.unwrap_or_default() as f32 / self.pixels()
    }

    /// What some words are drawn with, once they are made smaller by a share.
    fn asked<'w>(&self, words: Words<'w>, share: f32) -> Option<AskedWords<'w>>
    where
        'a: 'w,
    {
        Some(AskedWords {
            text: words.text,
            style: &words.lettering.style,
            definition: self.look.letterings.get(&words.lettering.style)?,
            density: words.lettering.size * share * self.pixels(),
            colour: words.colour,
        })
    }

    /// Pixels of a unit.
    fn pixels(&self) -> f32 {
        self.scale * self.ui.ctx().pixels_per_point()
    }
}
