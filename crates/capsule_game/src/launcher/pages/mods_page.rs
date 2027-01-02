use egui::{Align2, Pos2, Rect, Vec2};

use super::ModSwitches;
use super::mod_switches::ModSwitch;
use crate::interface::InterfaceTexts;
use crate::launcher::LauncherInput;
use crate::launcher::drawing::{
    Brush, ButtonState, Side, Words, draw_button, draw_footer, draw_header, draw_panel, draw_screw,
};

/// Room of the list that shows where the player is in it, as a share of what is on its right.
const RAIL_SHARE: f32 = 1.0 / 3.0;
/// Seconds what shows the chosen line takes to go to another one.
const BAR_TIME: f32 = 0.08;

/// The mods, which the player turns on and off.
#[derive(Debug, Clone, Default)]
pub struct ModsPage {
    switches: ModSwitches,
    /// The chosen line, the one after the last mod being the button that goes back.
    line: usize,
    /// The first mod that is seen.
    first: usize,
}

/// Where the lines are.
#[derive(Debug, Clone, Copy)]
struct ListPlace {
    panel: Rect,
    /// How many mods are seen at once.
    rows: usize,
    /// Height of a line.
    step: f32,
    /// Room of what shows where the player is in a list that goes on.
    rail: f32,
}

impl ModsPage {
    /// Shows some mods.
    pub fn new(switches: ModSwitches) -> Self {
        Self {
            switches,
            ..Self::default()
        }
    }

    /// The mods as the player has them now.
    pub const fn switches(&self) -> &ModSwitches {
        &self.switches
    }

    /// Draws the page, and tells whether the player leaves it.
    pub fn show(&mut self, brush: Brush, input: LauncherInput, texts: &InterfaceTexts) -> bool {
        let room = draw_header(brush, texts.interface("mods"));
        let room = draw_footer(brush, room);
        let sizes = &brush.look.sizes.mods.button;
        let margin = brush.look.window.panel.margin;
        let (room, under) = room.split_top_bottom_at_y(room.bottom() - margin - sizes.height);
        let button = Align2::CENTER_TOP.align_size_within_rect(Vec2::new(sizes.width, sizes.height), under);
        let place = self.place(brush, room);

        let mut is_left = self.follow(input);
        self.first = self.seen(input, place.rows);
        draw_panel(brush, place.panel);
        self.show_lines(brush, place, input, texts);
        if place.rail > 0.0 {
            self.draw_rail(brush, place);
        }

        let count = self.switches.list().len();
        let zone = brush.zone(button, "back");
        if zone.hovered() && input.is_pointed {
            self.line = count;
        }
        is_left |= zone.clicked();
        let name = texts.control("cancel");
        let state = ButtonState {
            is_chosen: self.line == count,
            is_usable: true,
        };
        draw_button(brush, button, name, &sizes.word, state);
        is_left
    }

    /// Follows the keys, and tells whether they leave the page.
    fn follow(&mut self, input: LauncherInput) -> bool {
        let count = self.switches.list().len();
        let lines = count as i32 + 1;
        self.line = (self.line as i32 + input.down).rem_euclid(lines) as usize;
        let Some(is_on) = self.switches.list().get(self.line).map(|switch| switch.is_on) else {
            return input.is_confirmed;
        };
        if input.is_confirmed {
            self.switches.turn(self.line, !is_on);
        } else if input.right != 0 {
            self.switches.turn(self.line, input.right > 0);
        }
        false
    }

    /// The first mod that is seen: the wheel moves the list, and the keys bring the chosen one back.
    fn seen(&self, input: LauncherInput, rows: usize) -> usize {
        let most = self.switches.list().len().saturating_sub(rows);
        let first = (self.first as i32 + input.wheel).clamp(0, most as i32) as usize;
        if input.down == 0 || self.line >= self.switches.list().len() {
            return first;
        }
        first.clamp((self.line + 1).saturating_sub(rows), self.line)
    }

    /// Puts the panel in the middle of a room, as high as its lines.
    fn place(&self, brush: Brush, room: Rect) -> ListPlace {
        let look = brush.look.window.panel;
        let count = self.switches.list().len();
        let most = room.height() - (look.margin + look.inside) * 2.0;
        let step = (most / count.max(1) as f32).clamp(look.least_step, look.step);
        let rows = ((most / step) as usize).clamp(1, count.max(1));
        let width = look.width.min(room.width() - look.margin);
        let size = Vec2::new(width, rows as f32 * step + look.inside * 2.0);
        ListPlace {
            panel: Align2::CENTER_CENTER.align_size_within_rect(size, room),
            rows,
            step,
            rail: if count > rows { look.rail } else { 0.0 },
        }
    }

    fn show_lines(&mut self, brush: Brush, place: ListPlace, input: LauncherInput, texts: &InterfaceTexts) {
        let window = &brush.look.window;
        let left = place.panel.left();
        let right = place.panel.right() - place.rail;
        let seen = self.first..(self.first + place.rows).min(self.switches.list().len());
        if seen.is_empty() {
            brush.write(Words {
                text: texts.interface("no_mod"),
                place: place.panel.center(),
                side: Side::Around,
                lettering: &brush.look.sizes.mods.choice,
                colour: window.colours.dim,
                most: place.panel.width(),
            });
        }
        let row_area = |row: f32| {
            let top = place.panel.top() + window.panel.inside + row * place.step;
            Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, top + place.step))
        };
        if seen.contains(&self.line) {
            let row = brush.eased("bar", (self.line - self.first) as f32, BAR_TIME);
            draw_bar(brush, row_area(row));
        }
        for (row, line) in seen.enumerate() {
            let area = row_area(row as f32);
            let zone = brush.zone(area, ("mod", line));
            if (zone.hovered() && input.is_pointed) || zone.clicked() {
                self.line = line;
            }
            let room = window.line.room;
            let middle = Pos2::new(right - window.line.end - room / 2.0, area.center().y);
            let choice = Rect::from_center_size(middle, Vec2::new(room, window.line.height));
            self.draw_name(brush, area, choice.left(), line, texts);
            if let Some(is_on) = show_choice(brush, choice, line, self.switches.list()[line].is_on, texts) {
                self.switches.turn(line, is_on);
            }
        }
    }

    /// Writes the name of a mod and its version, up to what tells whether it is on.
    fn draw_name(&self, brush: Brush, area: Rect, right: f32, line: usize, texts: &InterfaceTexts) {
        let ModSwitch { manifest, .. } = &self.switches.list()[line];
        let window = &brush.look.window;
        let sizes = &brush.look.sizes.mods;
        let gap = window.line.note.gap;
        let left = Pos2::new(area.left() + window.line.side, area.center().y);
        let most = right - left.x - gap;
        let note = brush.width(&manifest.version, &sizes.note);
        let languages = texts.languages().iter().map(String::as_str);
        let is_whole = self.switches.has_needs(line);
        let width = brush.write(Words {
            text: manifest.name.in_languages(languages),
            place: left,
            side: Side::After,
            lettering: &sizes.word,
            colour: if is_whole {
                window.colours.light
            } else {
                window.colours.dim
            },
            most: most - note - gap,
        });
        brush.write(Words {
            text: &manifest.version,
            place: left + Vec2::new(width.min(most - note - gap) + gap, 0.0),
            side: Side::After,
            lettering: &sizes.note,
            colour: window.colours.dim,
            most,
        });
    }

    /// Shows which part of a list that goes on is seen.
    fn draw_rail(&self, brush: Brush, place: ListPlace) {
        let window = &brush.look.window;
        let width = place.rail * RAIL_SHARE;
        let height = (place.rows as f32 - 0.5) * place.step;
        let middle = Pos2::new(place.panel.right() - place.rail, place.panel.center().y);
        let whole = Rect::from_center_size(middle, Vec2::new(width, height));
        let count = self.switches.list().len() as f32;
        let long = height * place.rows as f32 / count;
        let down = height * self.first as f32 / count;
        brush.fill_round(whole, window.colours.well);
        let seen = Rect::from_min_size(whole.left_top() + Vec2::new(0.0, down), Vec2::new(width, long));
        brush.fill_round(seen, window.colours.edge);
    }
}

/// Draws what shows the chosen line, whose screw turns.
pub(super) fn draw_bar(brush: Brush, area: Rect) {
    let window = &brush.look.window;
    let bar = window.bar;
    let area = area.shrink2(Vec2::new(bar.margin, bar.gap / 2.0));
    brush.fill_round(area, window.colours.bar);
    let place = Pos2::new(area.left() + bar.screw.side - bar.margin, area.center().y);
    let angle = brush.turned(0.0, bar.screw.turn);
    draw_screw(brush, place, bar.screw.size, angle, window.colours.sun);
}

/// Draws the launcher's yes/no choice and gives the side the player chooses.
pub(super) fn show_choice(
    brush: Brush,
    area: Rect,
    line: usize,
    is_on: bool,
    texts: &InterfaceTexts,
) -> Option<bool> {
    let window = &brush.look.window;
    brush.fill_round(area, window.colours.well);
    let (left, right) = area.split_left_right_at_fraction(0.5);
    let mut chosen = None;
    for (side, text, is_right) in [(left, "no", false), (right, "yes", true)] {
        let is_there = is_on == is_right;
        if is_there {
            brush.fill_round(side.shrink(window.line.inside), window.colours.sun);
        }
        brush.write(Words {
            text: texts.interface(text),
            place: side.center(),
            side: Side::Around,
            lettering: &brush.look.sizes.mods.choice,
            colour: if is_there {
                window.colours.ink
            } else {
                window.colours.dim
            },
            most: side.width() - side.height() / 2.0,
        });
        if brush.zone(side, ("choice", line, is_right)).clicked() {
            chosen = Some(is_right);
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use capsule_content::modification::{Modification, ModificationManifest, ModificationRole};

    use super::*;

    fn page(count: usize) -> ModsPage {
        let found = (0..count).map(|number| {
            let id = format!("mod_{number}").parse().expect("a valid name");
            Modification {
                folder: "mods".into(),
                manifest: ModificationManifest::new(id, "1.0"),
                role: ModificationRole::Added,
            }
        });
        ModsPage::new(ModSwitches::new(found.collect(), &BTreeMap::new(), &[]))
    }

    fn down(down: i32) -> LauncherInput {
        LauncherInput {
            down,
            ..LauncherInput::default()
        }
    }

    #[test]
    fn the_button_that_goes_back_is_under_the_last_mod() {
        let confirmed = LauncherInput {
            is_confirmed: true,
            ..LauncherInput::default()
        };
        let mut page = page(2);
        assert!(!page.follow(confirmed));
        assert!(!page.switches.list()[0].is_on);
        assert!(!page.follow(down(-1)));
        assert!(page.follow(confirmed));
        assert!(!page.follow(down(1)));
        assert_eq!(page.line, 0);
    }

    #[test]
    fn the_sides_turn_a_mod_on_and_off() {
        let mut page = page(1);
        let right = |right| LauncherInput {
            right,
            ..LauncherInput::default()
        };
        page.follow(right(1));
        assert!(page.switches.list()[0].is_on);
        page.follow(right(-1));
        assert!(!page.switches.list()[0].is_on);
    }

    #[test]
    fn the_list_follows_the_chosen_line() {
        let mut page = page(10);
        page.line = 5;
        page.first = page.seen(down(1), 4);
        assert_eq!(page.first, 2);
        page.line = 1;
        page.first = page.seen(down(-1), 4);
        assert_eq!(page.first, 1);
        let wheel = LauncherInput {
            wheel: 30,
            ..LauncherInput::default()
        };
        assert_eq!(page.seen(wheel, 4), 6);
    }
}
