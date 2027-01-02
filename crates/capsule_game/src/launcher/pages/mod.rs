//! What the player sees and chooses before the game.

mod disc_list;
mod disc_question;
mod home_act;
mod home_button;
mod home_page;
mod home_place;
mod mod_switches;
mod mods_page;
mod refusal_box;
mod update_panel;
mod waiting_page;

pub use disc_list::{DiscAction, DiscList, DiscRow};
pub use disc_question::DiscQuestion;
pub use home_act::HomeAct;
pub use home_button::HomeButton;
pub use home_page::{HomeContent, HomePage};
use home_place::HomePlace;
pub use mod_switches::ModSwitches;
pub use mods_page::ModsPage;
use refusal_box::{draw_refusal, refusal_height};
use update_panel::draw_update;
pub use waiting_page::draw_waiting;
