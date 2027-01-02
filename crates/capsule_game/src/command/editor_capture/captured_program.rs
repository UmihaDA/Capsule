use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, ensure};
use capsule_render::device::PictureTarget;
use capsule_render::renderer::DrawTarget;
use egui::{Event, RawInput};
use wgpu::CommandEncoderDescriptor;

use crate::background::Pending;
use crate::command::gesture::{EditorGesture, GesturePicture};
use crate::drawing::{GamePicture, PictureLayout, PicturePainter};
use crate::input::{ControlPorts, ControlSheet};
use crate::interface::InterfacePainter;
use crate::program::{FileQuestion, Program, ProgramRequest};

/// Time between two pictures.
const PICTURE_TIME: Duration = Duration::from_nanos(16_666_667);
/// Pictures before the first gesture and after the last one, so that the interface is complete.
const QUIET_PICTURES: usize = 4;
/// Time between two looks at what the other threads make.
const PATIENCE: Duration = Duration::from_millis(30);
/// Longest time they take.
const LONGEST_WORK: Duration = Duration::from_mins(5);
/// Name of the thread that gives the file that is chosen.
const CHOOSER: &str = "file";

/// The program without any window, picture after picture, while something is done in it.
#[derive(Debug)]
pub struct CapturedProgram<'a> {
    /// The program.
    pub program: Program,
    /// What draws the pictures.
    pub painter: &'a mut PicturePainter,
    /// The picture.
    pub target: DrawTarget<'a>,
    /// The keys.
    pub controls: ControlSheet<'a>,
    interface: InterfacePainter,
    beginning: Instant,
    /// Time of the last picture, from the beginning.
    time: Duration,
}

impl<'a> CapturedProgram<'a> {
    /// Prepares to show a program.
    pub fn new(
        program: Program,
        painter: &'a mut PicturePainter,
        target: DrawTarget<'a>,
        controls: ControlSheet<'a>,
    ) -> Self {
        Self {
            interface: InterfacePainter::new(&painter.graphics, PictureTarget::FORMAT),
            beginning: Instant::now(),
            time: Duration::ZERO,
            program,
            painter,
            target,
            controls,
        }
    }

    /// Shows the program until what the players hold, for some pictures each time, then what is done are over.
    ///
    /// # Errors
    /// Fails when a file is given without having been asked, when the program leaves, or when it never stops working.
    pub fn play(
        &mut self,
        held: impl Iterator<Item = (u32, ControlPorts)>,
        gestures: &[EditorGesture],
    ) -> anyhow::Result<()> {
        let held = held.flat_map(|(pictures, held)| {
            let picture = GesturePicture {
                held,
                ..GesturePicture::default()
            };
            std::iter::repeat_n(picture, pictures as usize)
        });
        let mut game = GamePicture::default();
        let quiet = || std::iter::repeat_n(GesturePicture::default(), QUIET_PICTURES);
        let gestures = gestures.iter().flat_map(EditorGesture::pictures);
        let mut pictures = quiet().chain(held).chain(gestures).chain(quiet()).peekable();
        let mut asked = None;
        let mut idle = Instant::now();
        while pictures.peek().is_some() || self.program.is_busy() {
            // Everything waits for what the other threads make.
            let picture = if self.program.is_busy() {
                ensure!(idle.elapsed() < LONGEST_WORK, "the program does not stop working");
                thread::sleep(PATIENCE);
                GesturePicture::default()
            } else {
                idle = Instant::now();
                pictures.next().unwrap_or_default()
            };
            let request = self.show(&mut game, &picture);
            if let Some(file) = picture.file {
                let question: FileQuestion = asked.take().context("the program asks no file")?;
                let choose = |_: &_| Ok(Pending::start(CHOOSER, move || vec![file])?);
                self.program.follow_choice(question, choose);
            }
            match request {
                Some(ProgramRequest::ChooseFile(question)) => asked = Some(question),
                Some(ProgramRequest::Quit | ProgramRequest::Restart(_)) => return Ok(()),
                Some(ProgramRequest::ChangeControls(_)) | None => {}
            }
        }
        Ok(())
    }

    /// Goes on to the next moment, and draws a picture.
    fn show(&mut self, game: &mut GamePicture, picture: &GesturePicture) -> Option<ProgramRequest> {
        self.time += PICTURE_TIME;
        let now = self.beginning + self.time;
        // Those of the picture before are larger on this one.
        self.program.finish_pictures();
        self.program.fit_window(self.target.size);
        self.program.advance(now, &picture.held, picture.asks_menu);
        if let Some(key) = picture.keypad {
            self.program.press(key);
        }
        let mut encoder = self
            .painter
            .graphics
            .device
            .create_command_encoder(&CommandEncoderDescriptor::default());
        let layout = PictureLayout::new(self.program.picture());
        let program = &self.program;
        game.draw(
            self.painter,
            &mut encoder,
            self.target,
            &layout,
            |painter, encoder, target| program.draw(painter, encoder, target),
        );
        let mut events = vec![Event::ModifiersChanged(picture.modifiers)];
        events.extend(picture.events.iter().cloned());
        let input = RawInput {
            time: Some(self.time.as_secs_f64()),
            events,
            ..RawInput::default()
        };
        let graphics = &self.painter.graphics;
        let (program, controls) = (&mut self.program, self.controls);
        let mut request = None;
        self.interface
            .draw(graphics, &mut encoder, self.target, input, |ui| {
                request = program.show(ui, controls).or(request.take());
            });
        graphics.queue.submit([encoder.finish()]);
        request
    }
}
