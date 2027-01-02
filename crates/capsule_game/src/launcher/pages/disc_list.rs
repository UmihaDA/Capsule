use std::path::PathBuf;

use egui::{Align2, Event, Key, Pos2, Rect, Ui, Vec2};

use super::mods_page::draw_bar;
use crate::interface::InterfaceTexts;
use crate::launcher::LauncherInput;
use crate::launcher::drawing::{
    Brush, ButtonState, Side, Words, draw_button, draw_corners, draw_footer, draw_header, draw_panel,
};

const SEARCH_AT: usize = 10;
const MAX_QUERY: usize = 64;

/// An edition, or one particular copy and the information on its disc.
#[derive(Debug)]
pub struct DiscRow {
    pub path: PathBuf,
    pub title: String,
    pub detail: String,
    pub note: String,
    pub selectable: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DiscAction {
    Choose(PathBuf),
    Add,
    Back,
}

/// The first page offers editions. Only the advanced page asks about files.
#[derive(Debug, Default)]
pub struct DiscList {
    advanced: bool,
    line: usize,
    first: usize,
    button: usize,
    query: String,
}

impl DiscList {
    pub fn show(
        &mut self,
        brush: Brush,
        ui: &Ui,
        texts: &InterfaceTexts,
        editions: &[DiscRow],
        copies: &[DiscRow],
        scanning: bool,
    ) -> Option<DiscAction> {
        let input = LauncherInput::read(ui);
        let window = &brush.look.window;
        let sizes = &brush.look.sizes.mods;
        let look = window.panel;
        if !scanning && editions.is_empty() {
            self.advanced = true;
        }
        let title = if self.advanced {
            "choose_disc"
        } else {
            "choose_edition"
        };
        let room = draw_header(brush, texts.interface(title));
        let room = draw_footer(brush, room);
        let (room, under) = room.split_top_bottom_at_y(room.bottom() - look.margin - sizes.button.height);
        let entries = if self.advanced { copies } else { editions };
        let searchable = self.advanced && entries.len() >= SEARCH_AT;
        if searchable {
            ui.input(|events| self.search(&events.events));
        }
        let found: Vec<_> = entries.iter().filter(|entry| self.matches(entry)).collect();
        let count = found.len();
        let search = if searchable { look.step } else { 0.0 };
        let height = room.height() - (look.inside + look.margin) * 2.0 - search;
        let step = if self.advanced {
            look.step
                .max(brush.height(&sizes.word) + brush.height(&sizes.choice) + window.bar.gap * 3.0)
        } else {
            look.step
        };
        let rows = ((height / step) as usize).clamp(1, count.max(1));
        self.follow(input, count, rows);
        let size = Vec2::new(
            (room.width() - look.margin * 2.0).min(look.width + window.line.room),
            look.inside * 2.0 + search + step * rows as f32,
        );
        let panel = Align2::CENTER_CENTER.align_size_within_rect(size, room);
        draw_panel(brush, panel);
        if count == 0 {
            let key = if scanning {
                "disc_scanning"
            } else {
                "disc_unreadable_label"
            };
            if self.query.is_empty() {
                brush.write(Words {
                    text: texts.interface(key),
                    place: panel.center(),
                    side: Side::Around,
                    lettering: &sizes.word,
                    colour: window.colours.sun,
                    most: panel.width() - window.line.side * 2.0,
                });
            }
        }
        if searchable {
            brush.write(Words {
                text: &format!("{}  {}", texts.interface("search"), self.query),
                place: panel.left_top() + Vec2::new(window.line.side, look.inside + search / 2.0),
                side: Side::After,
                lettering: &sizes.choice,
                colour: window.colours.sun,
                most: panel.width() - window.line.side * 2.0,
            });
        }
        for (row, (line, entry)) in found.iter().enumerate().skip(self.first).take(rows).enumerate() {
            let top = panel.top() + look.inside + search + row as f32 * step;
            let area = Rect::from_min_size(Pos2::new(panel.left(), top), Vec2::new(panel.width(), step));
            let zone = brush.zone(area, ("disc", self.advanced, line));
            if zone.hovered() && input.is_pointed {
                self.line = line;
            }
            if self.line == line {
                draw_bar(brush, area);
            }
            draw_row(brush, area, entry);
            if entry.selectable && (zone.clicked() || self.line == line && input.is_confirmed) {
                return Some(DiscAction::Choose(entry.path.clone()));
            }
        }
        let position = (self.line + 1).min(count);
        let caption = if self.advanced {
            found
                .get(self.line)
                .map(|row| row.path.display().to_string())
                .unwrap_or_default()
        } else if scanning {
            String::new()
        } else {
            format!("{}  {}", texts.interface("disc_copies"), copies.len())
        };
        draw_corners(brush, [&caption, &format!("{position} / {count}")]);
        let names = match (scanning, editions.is_empty(), self.advanced) {
            (true, _, _) => &["cancel"][..],
            (_, true, _) => &["cancel", "disc_add"][..],
            (_, _, true) => &["cancel", "disc_add", "disc_editions_label"][..],
            (_, _, false) => &["cancel", "disc_add", "disc_advanced"][..],
        };
        self.buttons(brush, under, texts, input, count, names)
    }

    fn buttons(
        &mut self,
        brush: Brush,
        under: Rect,
        texts: &InterfaceTexts,
        input: LauncherInput,
        count: usize,
        names: &[&str],
    ) -> Option<DiscAction> {
        let buttons = names.len();
        let sizes = &brush.look.sizes.mods.button;
        let gap = brush.look.window.panel.margin;
        let width = sizes
            .width
            .min((under.width() - (buttons + 1) as f32 * gap) / buttons as f32);
        let middle = under.center_top() + Vec2::new(0.0, sizes.height / 2.0);
        if self.line == count {
            self.button = (self.button as i32 + input.right).rem_euclid(buttons as i32) as usize;
        }
        for (index, &name) in names.iter().enumerate() {
            let offset = index as f32 - (buttons - 1) as f32 / 2.0;
            let center = middle + Vec2::new(offset * (width + gap), 0.0);
            let area = Rect::from_center_size(center, Vec2::new(width, sizes.height));
            let zone = brush.zone(area, name);
            if zone.hovered() && input.is_pointed {
                self.line = count;
                self.button = index;
            }
            let chosen = self.line == count && self.button == index;
            draw_button(
                brush,
                area,
                texts.interface(name),
                &sizes.word,
                ButtonState {
                    is_chosen: chosen,
                    is_usable: true,
                },
            );
            if zone.clicked() || chosen && input.is_confirmed {
                match index {
                    0 => return Some(DiscAction::Back),
                    1 => return Some(DiscAction::Add),
                    _ => self.toggle(),
                }
            }
        }
        None
    }

    fn toggle(&mut self) {
        *self = Self {
            advanced: !self.advanced,
            ..Self::default()
        };
    }

    fn follow(&mut self, input: LauncherInput, count: usize, rows: usize) {
        let step = input.down + input.wheel;
        self.line = (self.line as i32 + step).rem_euclid(count as i32 + 1) as usize;
        if self.line < count {
            self.first = self.first.clamp((self.line + 1).saturating_sub(rows), self.line);
        }
        self.first = self.first.min(count.saturating_sub(rows));
    }

    fn matches(&self, row: &DiscRow) -> bool {
        self.query.is_empty()
            || [&row.title, &row.detail, &row.note]
                .into_iter()
                .any(|value| value.to_lowercase().contains(&self.query))
            || row.path.to_string_lossy().to_lowercase().contains(&self.query)
    }

    fn search(&mut self, events: &[Event]) {
        for event in events {
            match event {
                Event::Text(text) | Event::Paste(text) if text != " " => {
                    let remaining = MAX_QUERY.saturating_sub(self.query.chars().count());
                    self.query.extend(
                        text.to_lowercase()
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(remaining),
                    );
                }
                Event::Key {
                    key: Key::Backspace,
                    pressed: true,
                    ..
                } => {
                    self.query.pop();
                }
                _ => continue,
            }
            self.first = 0;
            self.line = 0;
        }
    }
}

fn draw_row(brush: Brush, area: Rect, entry: &DiscRow) {
    let sizes = &brush.look.sizes.mods;
    let window = &brush.look.window;
    let right = area.right() - window.line.end;
    let left = area.left() + window.line.side;
    let middle = area.center().y;
    let note = brush.width(&entry.note, &sizes.choice).min((right - left) / 3.0);
    let offset = if entry.detail.is_empty() {
        0.0
    } else {
        area.height() / 5.0
    };
    let title = Words {
        text: &entry.title,
        place: Pos2::new(left, middle - offset),
        side: Side::After,
        lettering: &sizes.word,
        colour: window.colours.light,
        most: right - left - note - window.line.note.gap,
    };
    if entry.detail.is_empty() {
        brush.write(title);
        return;
    }
    brush.write_fitted(title);
    brush.write_fitted(Words {
        text: &entry.detail,
        place: Pos2::new(left, middle + offset),
        lettering: &sizes.choice,
        colour: window.colours.sun,
        most: right - left,
        ..title
    });
    brush.write(Words {
        text: &entry.note,
        place: Pos2::new(right, middle - offset),
        side: Side::Before,
        lettering: &sizes.choice,
        colour: window.colours.sun,
        most: note,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_scrolls_to_the_selected_disc_and_wraps_through_back() {
        let mut list = DiscList::default();
        let down = |down| LauncherInput {
            down,
            ..LauncherInput::default()
        };
        list.follow(down(9), 10, 4);
        assert_eq!((list.line, list.first), (9, 6));
        list.follow(down(1), 10, 4);
        assert_eq!(list.line, 10);
        list.follow(down(1), 10, 4);
        assert_eq!((list.line, list.first), (0, 0));
        list.search(&[Event::Text("US".to_owned())]);
        assert_eq!(list.query, "us");
        list.follow(down(1), 0, 1);
        assert_eq!(list.line, 0);
    }

    #[test]
    fn switching_back_to_editions_clears_the_file_search() {
        let mut list = DiscList::default();
        list.toggle();
        assert!(list.advanced);
        list.search(&[Event::Text("GG4E".to_owned())]);
        assert!(list.matches(&DiscRow {
            path: "backup.zip/game.iso".into(),
            title: "game.iso".to_owned(),
            detail: "GotchaForceUsa   GG4E08".to_owned(),
            note: "ISO".to_owned(),
            selectable: true,
        }));
        list.toggle();
        assert!(!list.advanced && list.query.is_empty());
    }
}
