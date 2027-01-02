//! The window the game is played in.

mod file_choice;
mod game_application;
mod game_window;
mod window_icon;
mod window_resize;

pub use game_application::GameApplication;
pub use game_window::{GameWindow, WindowSetup};
pub use window_icon::read_icon;
