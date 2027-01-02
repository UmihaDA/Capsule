//! What comes before the game: the disc, the mods and the next version.
//!
//! The disc is read meanwhile, for the game to start as soon as the player asks for it.

mod disc_state;
mod drawing;
mod launcher_input;
mod launcher_request;
mod launcher_room;
mod launcher_setup;
mod launcher_stage;
mod look;
mod pages;
mod start_problem;
mod update_server;
mod update_watch;

pub use disc_state::DiscState;
use launcher_input::LauncherInput;
pub use launcher_request::LauncherRequest;
use launcher_room::LauncherRoom;
pub use launcher_setup::{LauncherSetup, UpdatePlace};
pub use launcher_stage::{Launcher, LauncherContent};
pub use look::LauncherLook;
pub use pages::{DiscAction, DiscList, DiscQuestion, DiscRow};
pub use start_problem::StartProblem;
pub use update_server::update_source;
use update_watch::UpdateWatch;
