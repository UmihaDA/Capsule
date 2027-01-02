use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use capsule_render::device::{DisplayFrame, DisplaySurface, GraphicsDevice};
use capsule_render::renderer::{DrawTarget, PixelFormat};
use capsule_screen::input::{PORT_COUNT, TypedText};
use glam::Vec2;
use tracing::{info, warn};
use wgpu::{CommandEncoderDescriptor, SurfaceTexture, TextureViewDescriptor};
use winit::dpi::LogicalSize;
use winit::event::{KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey, PhysicalKey};
use winit::window::{Fullscreen, Icon, Window};

use super::file_choice::choose_file;
use super::window_resize::WindowResize;
use crate::drawing::{GamePicture, PictureLayout, PicturePainter};
use crate::free_view::ViewKey;
use crate::input::Controls;
use crate::input::bindings::{BindingChange, BindingsFile};
use crate::interface::{WindowInterface, show_picture_rate};
use crate::program::{Program, ProgramRequest, ProgramSetup};
use crate::settings::DisplaySettings;
use crate::timing::{LiveMeter, PictureClock, PictureCounter, PictureMoments};

const TITLE: &str = "Capsule";
/// Seconds in which a display shows as many pictures as its rate, given in thousandths of a hertz.
const RATE_PERIOD: f64 = 1000.0;

/// What a window needs to open.
#[derive(Debug)]
pub struct WindowSetup {
    /// What the program starts with.
    pub program: ProgramSetup,
    /// Keys and buttons.
    pub bindings: BindingsFile,
    /// Picture of the window in the title bar and the task bar, if there is one.
    pub icon: Option<Icon>,
    /// Whether the window takes the focus when it opens.
    pub takes_focus: bool,
    /// Whether the log tells how long the pictures take.
    pub is_timed: bool,
}

/// What happened while a picture was drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureOutcome {
    /// Whether the player wants to leave.
    pub is_over: bool,
    /// Whether the picture has been shown.
    pub is_visible: bool,
}

/// The window, and the program in it.
#[derive(Debug)]
pub struct GameWindow {
    window: Arc<Window>,
    painter: PicturePainter,
    game: GamePicture,
    surface: DisplaySurface,
    resize: WindowResize,
    interface: WindowInterface,
    controls: Controls,
    clock: PictureClock,
    /// What tells how long the pictures take, if the player asks for it.
    meter: Option<LiveMeter>,
    /// What counts the pictures of a second for the player to read them.
    counter: PictureCounter,
    program: Program,
    /// The system sends one event per file in a drop.
    dropped_discs: Vec<PathBuf>,
    /// The settings the window follows at the moment.
    display: DisplaySettings,
    /// Whether the window was maximised before it covered the display.
    was_maximised: bool,
    /// The program that comes after this one, if the player asks for it.
    next_program: Option<PathBuf>,
}

impl GameWindow {
    /// Opens the window and starts the program.
    ///
    /// # Errors
    /// Fails when the window or the graphics card cannot be used.
    pub fn open(event_loop: &ActiveEventLoop, setup: WindowSetup) -> anyhow::Result<Self> {
        let display = setup.program.settings.display.clone();
        let attributes = Window::default_attributes()
            .with_title(TITLE)
            .with_inner_size(LogicalSize::<u32>::from(display.size))
            .with_fullscreen(full_screen(&display))
            .with_window_icon(setup.icon)
            .with_active(setup.takes_focus);
        let window = event_loop
            .create_window(attributes)
            .context("cannot open a window")?;
        let window = Arc::new(window);
        let (graphics, mut surface) = pollster::block_on(GraphicsDevice::with_window(
            Arc::clone(&window),
            window.inner_size().into(),
        ))?;
        surface.wait_for_display(&graphics, display.vertical_sync);
        let interface = WindowInterface::new(&window, &graphics, surface.format());
        let format = PixelFormat {
            colour: surface.format(),
            samples: display.samples,
        };
        let painter = PicturePainter::new(graphics, format);
        info!("window opened");
        Ok(Self {
            clock: PictureClock::new(awaited_interval(&window, &display), Instant::now()),
            meter: setup.is_timed.then(LiveMeter::default),
            counter: PictureCounter::default(),
            controls: Controls::new(setup.bindings)?,
            program: Program::new(setup.program, &painter, surface.size()),
            dropped_discs: Vec::new(),
            game: GamePicture::default(),
            window,
            painter,
            surface,
            resize: WindowResize::default(),
            interface,
            display,
            was_maximised: false,
            next_program: None,
        })
    }

    /// Asks the system for the next picture.
    pub fn request_picture(&self) {
        self.window.request_redraw();
    }

    /// Asks the player what becomes of what is not written before the end, and tells whether nothing is.
    pub fn quit(&mut self) -> bool {
        self.program.quit()
    }

    /// Follows what happens to the window.
    pub fn on_event(&mut self, event: &WindowEvent) {
        if let WindowEvent::KeyboardInput { event, .. } = event
            && self.press_view_key(event)
        {
            return;
        }
        let has_menu = self.program.has_menu();
        let is_waiting = self.program.is_waiting_for_key();
        let is_key = matches!(event, WindowEvent::KeyboardInput { .. });
        if has_menu && !(is_waiting && is_key) {
            self.interface.on_event(&self.window, event);
        }
        match event {
            WindowEvent::Resized(size) => {
                self.resize.request((*size).into());
                if !matches!(self.resize, WindowResize::Hidden) {
                    self.request_picture();
                }
            }
            // The window may be on another display.
            WindowEvent::Moved(_) => self.follow_monitor(),
            WindowEvent::KeyboardInput { event, .. } => {
                let is_written = self.write(event);
                let is_taken = is_waiting || is_written || (has_menu && self.interface.takes_keys());
                self.controls.on_key(event, is_taken, Instant::now());
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let is_main = *button == MouseButton::Left;
                let is_taken = has_menu || is_waiting || (is_main && self.program.follows_pointer());
                self.controls.on_mouse(*button, *state, is_taken, Instant::now());
                // The press that asks for a key is released while the key is awaited.
                if is_main && !(is_waiting && state.is_pressed()) {
                    self.program.press_pointer(state.is_pressed());
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.program
                    .point(Some(Vec2::new(position.x as f32, position.y as f32)));
            }
            WindowEvent::CursorLeft { .. } => self.program.point(None),
            WindowEvent::DroppedFile(disc) if self.program.takes_disc() => {
                self.dropped_discs.push(disc.clone())
            }
            WindowEvent::Focused(is_focused) => self.controls.focus(*is_focused),
            _ => {}
        }
    }

    /// Gives the editor of the models a key of the keypad, unless a text takes it, and tells whether it was one.
    fn press_view_key(&mut self, event: &KeyEvent) -> bool {
        let PhysicalKey::Code(code) = event.physical_key else {
            return false;
        };
        let is_free = self.program.takes_keypad() && !self.interface.takes_keys();
        let Some(key) = ViewKey::of(code).filter(|_| is_free) else {
            return false;
        };
        if event.state.is_pressed() {
            self.program.press(key);
        }
        true
    }

    /// Gives the screen of the player the letter of a key when it wants them, and tells whether it has.
    fn write(&self, event: &KeyEvent) -> bool {
        if !self.program.is_writing() {
            return false;
        }
        let is_erased = event.logical_key == Key::Named(NamedKey::Backspace);
        let text = match &event.logical_key {
            Key::Named(NamedKey::Backspace) => TypedText::ERASE.to_string(),
            Key::Named(NamedKey::Enter) => TypedText::END.to_string(),
            _ => match &event.text {
                Some(text) if !text.chars().any(char::is_control) => text.to_string(),
                _ => return false,
            },
        };
        // The key that has opened the screen may still be down.
        if event.state.is_pressed() && (is_erased || !event.repeat) {
            self.program.write(&text);
        }
        true
    }

    /// Makes the program go on until now and draws it.
    ///
    /// # Errors
    /// Fails when the graphics card fails.
    pub fn draw(&mut self) -> anyhow::Result<PictureOutcome> {
        self.painter.graphics.check()?;
        if !self.dropped_discs.is_empty() {
            self.program.add_discs(std::mem::take(&mut self.dropped_discs));
        }
        // The display asks for the next picture here, which is what makes the pictures regular.
        let frame = self.next_frame();
        let begun = Instant::now();
        let now = self.clock.next(begun);
        let requests = self.controls.update(now);
        if requests.full_screen {
            let display = self.program.display_mut();
            display.full_screen = !display.full_screen;
        }
        let had_menu = self.program.has_menu();
        let mut asks_menu = requests.menu;
        if had_menu && !self.program.is_waiting_for_key() && !self.program.is_trying() {
            for button in requests.presses {
                asks_menu |= self.interface.press(button);
            }
        }
        self.program.fit_window(self.surface.size());
        self.program.advance(now, &self.controls.state(now), asks_menu);
        self.controls.shake(self.program.shaken());
        let played = Instant::now();
        let request = match frame {
            DisplayFrame::Ready(frame) => Some(self.draw_picture(frame)),
            DisplayFrame::Skipped => None,
        };
        self.measure(
            PictureMoments {
                begun,
                shown: now,
                played,
                ready: Instant::now(),
            },
            request.is_some(),
        );
        if self.program.has_menu() != had_menu {
            // The release of what is down goes elsewhere.
            self.controls.release_all();
        }
        self.controls.end_picture();
        self.follow_display();
        let is_visible = request.is_some();
        let mut is_over = self.program.is_over();
        match request.flatten() {
            None => {}
            Some(ProgramRequest::Quit) => is_over = true,
            Some(ProgramRequest::Restart(program)) => {
                self.next_program = Some(program);
                is_over = true;
            }
            Some(ProgramRequest::ChooseFile(question)) => {
                let choose = |question: &_| choose_file(&self.window, TITLE, question);
                self.program.follow_choice(question, choose);
            }
            Some(ProgramRequest::ChangeControls(change)) => self.change_controls(&change),
        }
        Ok(PictureOutcome { is_over, is_visible })
    }

    /// Resizing waits for the graphics card, so do it only once per picture.
    fn next_frame(&mut self) -> DisplayFrame {
        match self.resize.next_picture(self.surface.size()) {
            WindowResize::Hidden => return DisplayFrame::Skipped,
            WindowResize::Unchanged => {}
            WindowResize::Requested(size) => {
                self.surface.resize(&self.painter.graphics, size);
                self.remember_size();
            }
        }
        self.surface.next_frame(&self.painter.graphics)
    }

    /// Remembers how long a picture took, if the player asks for it.
    fn measure(&mut self, moments: PictureMoments, is_visible: bool) {
        let Some(meter) = &mut self.meter else {
            return;
        };
        if is_visible {
            meter.record(moments, display_interval(&self.window));
        } else {
            meter.pause();
        }
    }

    /// Follows the display the window is on.
    fn follow_monitor(&mut self) {
        self.clock
            .set_interval(awaited_interval(&self.window, &self.display));
    }

    /// Changes the keys, or tells why it is impossible.
    fn change_controls(&mut self, change: &BindingChange) {
        if let Err(error) = self.controls.change(change) {
            let error = anyhow::Error::from(error);
            warn!("the keys are not changed: {error:?}");
            self.program.report(format!("{error:#}"));
        }
        // The key that has just been chosen may still be down, and does nothing before it is pressed again.
        self.controls.release_all();
    }

    /// Remembers what the player has chosen before the end, and gives the program that comes after this one.
    pub fn close(&mut self) -> Option<PathBuf> {
        // The graphics card can take seconds to put everything away.
        self.window.set_visible(false);
        self.controls.shake([false; PORT_COUNT]);
        self.program.close();
        self.next_program.take()
    }

    /// Draws the program and what is over it, and gives what the player asks.
    fn draw_picture(&mut self, frame: SurfaceTexture) -> Option<ProgramRequest> {
        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        let target = DrawTarget::new(&view, self.surface.size());
        let mut encoder = self
            .painter
            .graphics
            .device
            .create_command_encoder(&CommandEncoderDescriptor::default());
        let layout = PictureLayout::new(self.program.picture());
        let program = &self.program;
        self.game.draw(
            &mut self.painter,
            &mut encoder,
            target,
            &layout,
            |painter, encoder, target| program.draw(painter, encoder, target),
        );
        self.counter.record(Instant::now());
        let rate = self.counter.rate().filter(|_| self.display.counts_pictures);
        let mut request = None;
        let program = &mut self.program;
        let controls = self.controls.sheet();
        let graphics = &self.painter.graphics;
        self.interface
            .draw(&self.window, graphics, &mut encoder, target, |interface| {
                request = program.show(interface, controls).or(request.take());
                if let Some(rate) = rate {
                    show_picture_rate(interface, rate);
                }
            });
        graphics.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        graphics.queue.present(frame);
        request
    }

    /// Applies the settings that have changed.
    fn follow_display(&mut self) {
        if *self.program.display() == self.display {
            return;
        }
        let display = self.program.display().clone();
        if display.full_screen != self.display.full_screen {
            self.cover_display(&display);
        }
        let graphics = &self.painter.graphics;
        if display.samples != self.display.samples {
            self.painter.scenes.set_samples(graphics, display.samples);
        }
        self.surface.wait_for_display(graphics, display.vertical_sync);
        self.display = display;
        self.follow_monitor();
    }

    /// Covers the display, or goes back to the window as it was.
    fn cover_display(&mut self, display: &DisplaySettings) {
        if display.full_screen {
            // A window that stays maximised meanwhile takes the size of the display for its own.
            self.was_maximised = self.window.is_maximized();
            self.window.set_maximized(false);
        }
        self.window.set_fullscreen(full_screen(display));
        if !display.full_screen {
            self.window.set_maximized(self.was_maximised);
        }
    }

    /// Keeps the size the player gives to the window, which the display gives to a window that covers it.
    fn remember_size(&mut self) {
        let is_free = self.window.fullscreen().is_none() && !self.window.is_maximized();
        let size: [u32; 2] = self
            .window
            .inner_size()
            .to_logical::<u32>(self.window.scale_factor())
            .into();
        if is_free && !size.contains(&0) {
            self.program.display_mut().size = size;
        }
    }
}

fn full_screen(display: &DisplaySettings) -> Option<Fullscreen> {
    display.full_screen.then_some(Fullscreen::Borderless(None))
}

/// Time between two pictures of the game, if it waits for the display and the system tells how long.
fn awaited_interval(window: &Window, display: &DisplaySettings) -> Option<Duration> {
    let interval = display.vertical_sync.then(|| display_interval(window));
    interval.flatten()
}

/// Time between two pictures of the display a window is on, if the system tells it.
fn display_interval(window: &Window) -> Option<Duration> {
    let rate = window.current_monitor()?.refresh_rate_millihertz()?;
    (rate > 0).then(|| Duration::from_secs_f64(RATE_PERIOD / f64::from(rate)))
}
