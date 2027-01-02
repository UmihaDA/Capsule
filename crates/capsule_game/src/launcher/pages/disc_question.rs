use egui::{Rect, Ui, Vec2};

use super::mods_page::{draw_bar, show_choice};
use crate::interface::InterfaceTexts;
use crate::launcher::LauncherInput;
use crate::launcher::drawing::{
    Brush, ButtonState, Paragraph, Side, Words, draw_button, draw_footer, draw_header, draw_panel,
};

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
enum Action {
    #[default]
    Cancel,
    Continue,
    Report,
}

/// Permission to keep the disc is separate from permission to open a report draft.
#[derive(Debug, Default)]
pub struct DiscQuestion {
    selected: Action,
    /// Only true when the player has requested a draft for this disc.
    pub report: bool,
}

impl DiscQuestion {
    /// Waits for the player to cancel or accept a disc without a recognised checksum.
    pub fn show(
        &mut self,
        brush: Brush,
        ui: &Ui,
        texts: &InterfaceTexts,
        id: &str,
        checksum: Option<&str>,
    ) -> Option<bool> {
        let input = LauncherInput::read(ui);
        let room = draw_header(brush, texts.interface("disc_unknown_checksum"));
        let room = draw_footer(brush, room);
        let sizes = &brush.look.sizes.mods;
        let window = &brush.look.window;
        let look = window.panel;
        let button = &sizes.button;
        let (room, under) = room.split_top_bottom_at_y(room.bottom() - look.margin - button.height);
        let rows = if checksum.is_some() { 6.0 } else { 3.0 };
        let width = (room.width() - look.margin * 2.0).min(look.width + window.line.room);
        let height = look.inside * 2.0 + rows * look.step;
        let panel = Rect::from_center_size(room.center(), Vec2::new(width, height));
        draw_panel(brush, panel);
        let line = |row: f32| panel.center_top() + Vec2::new(0.0, look.inside + row * look.step);
        let words = Words {
            text: &format!("{}   {id}", texts.disc(id).unwrap_or(id)),
            place: line(0.5),
            side: Side::Around,
            lettering: &sizes.word,
            colour: window.colours.sun,
            most: width - window.line.end * 2.0,
        };
        brush.write(words);
        let problem = if checksum.is_some() {
            "disc_changed"
        } else {
            "disc_unverified"
        };
        let message = texts.interface(problem).to_uppercase();
        let lines = brush.cut(Paragraph {
            text: &message,
            width: words.most,
            lettering: &sizes.choice,
            rows: 3,
        });
        for (index, text) in lines.iter().enumerate() {
            let offset = index as f32 - (lines.len() - 1) as f32 / 2.0;
            brush.write(Words {
                text,
                place: line(1.9) + Vec2::new(0.0, offset * window.line.height),
                lettering: &sizes.choice,
                colour: window.colours.light,
                ..words
            });
        }
        let answer = self.follow(input, checksum.is_some());
        if let Some(checksum) = checksum {
            let hash = Rect::from_center_size(line(3.2), Vec2::new(words.most, look.least_step));
            brush.fill_round(hash, window.colours.well);
            brush.write(Words {
                text: &format!("SHA-1   {checksum}"),
                place: hash.center(),
                lettering: &sizes.choice,
                most: hash.width() - look.least_step,
                ..words
            });
            brush.write(Words {
                text: texts.interface("disc_report"),
                place: line(4.35),
                lettering: &sizes.choice,
                colour: window.colours.light,
                ..words
            });
            let row = Rect::from_center_size(line(5.35), Vec2::new(width, look.step));
            let choice =
                Rect::from_center_size(row.center(), Vec2::new(window.line.room, window.line.height));
            if brush.zone(row, "report row").hovered() && input.is_pointed {
                self.selected = Action::Report;
            }
            if self.selected == Action::Report {
                draw_bar(brush, row);
            }
            if let Some(report) = show_choice(brush, choice, 0, self.report, texts) {
                self.report = report;
                self.selected = Action::Report;
            }
        }
        let middle = under.center_top() + Vec2::new(0.0, button.height / 2.0);
        let width = button.width.min((under.width() - 3.0 * look.margin) / 2.0);
        for (action, name, direction) in [
            (Action::Cancel, "cancel", -1.0),
            (Action::Continue, "disc_continue", 1.0),
        ] {
            let center = middle + Vec2::new(direction * (width + look.margin) / 2.0, 0.0);
            let area = Rect::from_center_size(center, Vec2::new(width, button.height));
            let zone = brush.zone(area, name);
            if zone.hovered() && input.is_pointed {
                self.selected = action;
            }
            draw_button(
                brush,
                area,
                texts.interface(name),
                &button.word,
                ButtonState {
                    is_chosen: self.selected == action,
                    is_usable: true,
                },
            );
            if zone.clicked() {
                return Some(action == Action::Continue);
            }
        }
        answer
    }

    fn follow(&mut self, input: LauncherInput, reportable: bool) -> Option<bool> {
        if input.down != 0 && reportable {
            self.selected = if self.selected == Action::Report {
                Action::Cancel
            } else {
                Action::Report
            };
        }
        if self.selected == Action::Report {
            if input.right != 0 {
                self.report = input.right > 0;
            } else if input.is_confirmed {
                self.report = !self.report;
            }
            return None;
        }
        if input.right != 0 {
            self.selected = if input.right > 0 {
                Action::Continue
            } else {
                Action::Cancel
            };
        }
        input.is_confirmed.then_some(self.selected == Action::Continue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_defaults_to_cancel_and_reporting_requires_its_own_choice() {
        let mut page = DiscQuestion::default();
        let confirm = LauncherInput {
            is_confirmed: true,
            ..LauncherInput::default()
        };
        assert_eq!(page.follow(confirm, true), Some(false));
        assert!(!page.report);
        assert_eq!(
            page.follow(LauncherInput { right: 1, ..confirm }, true),
            Some(true)
        );
        assert!(!page.report);
        assert_eq!(page.follow(LauncherInput { down: -1, ..confirm }, true), None);
        assert!(page.report);
        let mut extracted = DiscQuestion::default();
        assert_eq!(
            extracted.follow(LauncherInput { down: -1, ..confirm }, false),
            Some(false)
        );
        assert!(!extracted.report);
    }
}
