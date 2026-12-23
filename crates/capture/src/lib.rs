//! Screen capture through ScreenCaptureKit: displays, windows, recording and the cursor log.

mod camera;
mod cursor;
mod microphone;
mod permission;
mod record;
mod shape;
mod sound;
mod timeline;
mod writer;

use std::fmt;
use std::path::Path;
use std::time::Duration;

use apple_cf::cg::Display as SystemDisplay;
use screencapturekit::error::SCError;
use screencapturekit::prelude::*;

pub use camera::{Camera, cameras};
pub use media::Codec;
pub use microphone::{Microphone, microphones};
pub use permission::{Permission, Sense};
pub use record::{Finished, RecordSettings, Recording};
pub use screencapturekit::cm::SCFrameStatus as FrameStatus;
pub use screencapturekit::prelude::{
    CGRect as Rect, CMSampleBuffer as Frame, CMSampleBufferSCExt as FrameExt,
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    safe fn CGPreflightScreenCaptureAccess() -> bool;
    safe fn CGRequestScreenCaptureAccess() -> bool;
    safe fn CGMainDisplayID() -> u32;
}

/// Whether macOS already lets us record the screen. Never shows a prompt.
pub fn has_permission() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Asks for screen recording permission. macOS shows its prompt only once and does not wait for
/// the answer, so `false` means "not allowed yet", not "refused".
pub fn request_permission() -> bool {
    CGRequestScreenCaptureAccess()
}

#[derive(Debug)]
pub enum Error {
    /// ScreenCaptureKit refused or ended the capture.
    Capture(SCError),
    /// macOS could not write the video. The file may be missing or incomplete.
    Recording(String),
    /// The file cannot be used, for example because it already exists.
    File(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Capture(error) => write!(f, "{error}"),
            Self::Recording(error) => write!(f, "recording failed: {error}"),
            Self::File(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<SCError> for Error {
    fn from(error: SCError) -> Self {
        Self::Capture(error)
    }
}

/// A display that can be captured. Sizes are in physical pixels.
pub struct Display {
    source: SCDisplay,
    pub id: u32,
    pub width: u32,
    pub height: u32,
    /// Pixels per point: 2.0 on a Retina display.
    pub scale: f64,
    /// Zero when the display does not report one.
    pub refresh_hz: f64,
}

/// Lists the connected displays. Fails without screen recording permission.
pub fn displays() -> Result<Vec<Display>, Error> {
    let displays = SCShareableContent::get()?.displays();
    Ok(displays
        .into_iter()
        // No mode means the display was disconnected after it was listed.
        .filter_map(|source| {
            let id = source.display_id();
            let mode = SystemDisplay::new(id).mode()?;
            Some(Display {
                id,
                width: mode.pixel_width() as u32,
                height: mode.pixel_height() as u32,
                scale: mode.pixel_width() as f64 / mode.width() as f64,
                refresh_hz: mode.refresh_rate(),
                source,
            })
        })
        .collect())
}

/// A window that can be captured.
pub struct Window {
    source: SCWindow,
    pub id: u32,
    pub app: String,
    pub process_id: u32,
    pub title: String,
    /// Not so while it is minimized, or on a desktop that is not shown, like that of a full screen
    /// app.
    pub is_on_screen: bool,
}

/// The shorter side of the smallest window that is listed, in points.
const SMALLEST_WINDOW: f64 = 50.0;

/// What tells the windows that a user knows from the helpers of an app.
struct Traits {
    process_id: u32,
    shorter_side: f64,
    has_title: bool,
    is_on_screen: bool,
}

impl Traits {
    /// `all` are the windows of all apps. Most of them were never meant to be seen.
    fn is_listed(&self, all: &[Self]) -> bool {
        // An app without any titles may still have a window that the user can see.
        let has_titles = |id| all.iter().any(|w| w.process_id == id && w.has_title);
        self.shorter_side >= SMALLEST_WINDOW
            && (self.has_title || self.is_on_screen && !has_titles(self.process_id))
    }
}

/// All windows in the layer of normal ones. Other layers hold menus, the Dock and overlays.
fn all_windows() -> Result<Vec<Window>, Error> {
    let content = SCShareableContent::create()
        .with_on_screen_windows_only(false)
        .with_exclude_desktop_windows(true)
        .get()?;
    let windows = content.windows().into_iter();
    let windows = windows.filter(|source| source.window_layer() == 0);
    let windows = windows.filter_map(|source| {
        let app = source.owning_application()?;
        Some(Window {
            id: source.window_id(),
            app: app.application_name(),
            process_id: app.process_id() as u32,
            title: source.title().unwrap_or_default().trim().to_owned(),
            is_on_screen: source.is_on_screen(),
            source,
        })
    });
    Ok(windows.collect())
}

/// Lists the windows of all apps, on every desktop. Fails without screen recording permission.
pub fn windows() -> Result<Vec<Window>, Error> {
    let mut windows = all_windows()?;
    let traits = windows.iter().map(|window| {
        let (width, height) = window.size();
        Traits {
            process_id: window.process_id,
            shorter_side: width.min(height),
            has_title: !window.title.is_empty(),
            is_on_screen: window.is_on_screen,
        }
    });
    let traits: Vec<_> = traits.collect();
    let mut is_listed = traits.iter().map(|window| window.is_listed(&traits));
    windows.retain(|_| is_listed.next() == Some(true));
    Ok(windows)
}

impl Window {
    /// Its width and height now, in points. They change while it comes out of the Dock.
    pub fn size(&self) -> (f64, f64) {
        let size = self.source.frame().size;
        (size.width, size.height)
    }
}

/// The window with this ID, or nothing if it was closed.
pub fn window(id: u32) -> Result<Option<Window>, Error> {
    Ok(all_windows()?.into_iter().find(|window| window.id == id))
}

/// What to capture.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Display(&'a Display),
    Window(&'a Window),
    /// Part of a display, in points from its top left corner.
    Area(&'a Display, Rect),
}

impl Source<'_> {
    /// The filter to record with. `hide_app` leaves out this app's own windows on a display.
    fn filter(self, hide_app: bool) -> Result<SCContentFilter, Error> {
        // Connects to the window server. Without it, a window filter crashes the process.
        CGMainDisplayID();
        let filter = SCContentFilter::create();
        let filter = match self {
            Self::Display(display) | Self::Area(display, _) if hide_app => {
                let apps = SCShareableContent::get()?.applications();
                let own: Vec<_> = apps.iter().filter(|app| is_own(app)).collect();
                filter
                    .with_display(&display.source)
                    .with_excluding_applications(&own, &[])
            }
            Self::Display(display) | Self::Area(display, _) => filter
                .with_display(&display.source)
                .with_excluding_windows(&[]),
            Self::Window(window) => filter.with_window(&window.source),
        };
        Ok(filter.build()?)
    }

    /// A filter that shows the same picture as `filter` but is not equal to it. Setting this one
    /// and then the real one makes macOS send a frame even if the screen is still. Setting the
    /// same filter again does nothing. Not known for windows.
    fn other_filter(self, hide_app: bool) -> Result<Option<SCContentFilter>, Error> {
        let (Self::Display(display) | Self::Area(display, _)) = self else {
            return Ok(None);
        };
        let filter = SCContentFilter::create().with_display(&display.source);
        let filter = if hide_app {
            let windows = SCShareableContent::get()?.windows();
            let is_own = |w: &&SCWindow| w.owning_application().is_some_and(|app| is_own(&app));
            let own: Vec<_> = windows.iter().filter(is_own).collect();
            filter.with_excluding_windows(&own)
        } else {
            filter.with_excluding_applications(&[], &[])
        };
        Ok(Some(filter.build()?))
    }
}

/// `area` on whole pixels, within `display` and with an even size, which video encoders need.
/// Otherwise macOS would have to scale the picture, which blurs it.
fn align(display: &Display, area: Rect) -> Rect {
    let along = |start: f64, length: f64, limit: u32| {
        let limit = f64::from(limit & !1);
        let length = ((length * display.scale / 2.0).round() * 2.0).clamp(2.0, limit);
        let start = (start * display.scale).round().clamp(0.0, limit - length);
        (start / display.scale, length / display.scale)
    };
    let (x, width) = along(area.origin.x, area.size.width, display.width);
    let (y, height) = along(area.origin.y, area.size.height, display.height);
    Rect::new(x, y, width, height)
}

fn is_own(app: &SCRunningApplication) -> bool {
    app.process_id() == std::process::id() as i32
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub fps: u32,
    /// Frames ScreenCaptureKit may have in flight, from 3 to 8. This sets most of the capture memory.
    pub queue_depth: u32,
    /// Output size in pixels, or `None` for the source's own size.
    pub size: Option<(u32, u32)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fps: 60,
            queue_depth: 4,
            size: None,
        }
    }
}

/// Everything needed to open a stream, and to open it again if macOS ends it.
struct Plan {
    filter: SCContentFilter,
    config: SCStreamConfiguration,
    /// Output size in pixels.
    size: (u32, u32),
    system_audio: bool,
    microphone: Option<Microphone>,
}

impl Plan {
    /// Captures `source` in 420v and sRGB.
    fn new(
        source: Source,
        settings: Settings,
        system_audio: bool,
        microphone: Option<Microphone>,
        show_cursor: bool,
        hide_app: bool,
    ) -> Result<Self, Error> {
        let filter = source.filter(hide_app)?;
        let area = match source {
            Source::Area(display, area) => Some(align(display, area)),
            _ => None,
        };
        let (width, height) = settings.size.unwrap_or_else(|| match source {
            Source::Area(display, area) => {
                let size = align(display, area).size;
                let pixels = |points: f64| (points * display.scale).round() as u32;
                (pixels(size.width), pixels(size.height))
            }
            Source::Display(display) => (display.width, display.height),
            Source::Window(_) => {
                let size = filter.content_rect().size;
                let scale = f64::from(filter.point_pixel_scale());
                ((size.width * scale) as u32, (size.height * scale) as u32)
            }
        });
        // Video encoders need even sizes.
        let size = (width & !1, height & !1);
        let mut config = SCStreamConfiguration::new()
            .with_width(size.0)
            .with_height(size.1)
            .with_pixel_format(PixelFormat::YCbCr_420v)
            .with_fps(settings.fps)
            .with_queue_depth(settings.queue_depth)
            .with_shows_cursor(show_cursor);
        if let Some(area) = area {
            config = config.with_source_rect(area);
        }
        // Fails only for a name with a null byte.
        let _ = config.set_color_space_name("kCGColorSpaceSRGB");
        if system_audio {
            config = config
                .with_captures_audio(true)
                .with_sample_rate(48_000)
                .with_channel_count(2)
                .with_excludes_current_process_audio(true);
        }
        if let Some(microphone) = &microphone {
            config = config.with_captures_microphone(true)?;
            if let Microphone::Device(id) = microphone {
                config = config.with_microphone_capture_device_id(id)?;
            }
        }
        Ok(Self {
            filter,
            config,
            size,
            system_audio,
            microphone,
        })
    }

    /// Leaves out the microphone the next time a stream is opened.
    fn drop_microphone(&mut self) {
        self.microphone = None;
        // Fails only before macOS 15.
        let _ = self.config.set_captures_microphone(false);
    }

    /// Creates a stream without starting it.
    fn open(
        &self,
        on_frame: impl Fn(Frame) + Send + Sync + 'static,
        on_audio: impl Fn(Frame) + Send + Sync + 'static,
        on_microphone: impl Fn(Frame) + Send + Sync + 'static,
        on_error: impl Fn(SCError) + Send + Sync + 'static,
    ) -> Result<SCStream, SCError> {
        let on_error = ErrorHandler::new(on_error);
        let mut stream = SCStream::new_with_delegate(&self.filter, &self.config, on_error)?;
        stream.add_output_handler(
            move |frame: Frame, _: SCStreamOutputType| on_frame(frame),
            SCStreamOutputType::Screen,
        )?;
        if self.system_audio {
            stream.add_output_handler(
                move |audio: Frame, _: SCStreamOutputType| on_audio(audio),
                SCStreamOutputType::Audio,
            )?;
        }
        if self.microphone.is_some() {
            stream.add_output_handler(
                move |audio: Frame, _: SCStreamOutputType| on_microphone(audio),
                SCStreamOutputType::Microphone,
            )?;
        }
        Ok(stream)
    }
}

/// How long a finished video is, or `None` if it cannot be played.
pub fn video_length(path: &Path) -> Option<Duration> {
    media::video_length(path)
}

/// A running capture that hands over each frame. Nothing is saved.
pub struct Capture {
    stream: SCStream,
}

impl Capture {
    /// Starts capturing `source`.
    ///
    /// `on_frame` runs on the capture queue. Each frame it keeps takes a slot from the
    /// `queue_depth` pool, so it must drop frames quickly or capture stalls.
    /// `on_error` runs when macOS reports that it ended the capture. It does not always report it:
    /// if another process of the same app was also capturing, its exit ends this capture silently.
    pub fn start(
        source: Source,
        settings: Settings,
        on_frame: impl Fn(Frame) + Send + Sync + 'static,
        on_error: impl Fn(Error) + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let plan = Plan::new(source, settings, false, None, true, false)?;
        let stream = plan.open(
            on_frame,
            |_| {},
            |_| {},
            move |error| on_error(error.into()),
        )?;
        stream.start_capture()?;
        Ok(Self { stream })
    }

    /// Stops the capture and waits until macOS confirms it.
    pub fn stop(self) -> Result<(), Error> {
        Ok(self.stream.stop_capture()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn traits(process_id: u32, side: f64, has_title: bool, is_on_screen: bool) -> Traits {
        Traits {
            process_id,
            shorter_side: side,
            has_title,
            is_on_screen,
        }
    }

    fn listed(all: &[Traits]) -> Vec<bool> {
        all.iter().map(|window| window.is_listed(all)).collect()
    }

    #[test]
    fn a_window_on_another_desktop_is_listed_without_its_helpers() {
        let full_screen = [
            traits(1, 1130.0, true, false),
            traits(1, 39.0, false, false),
            traits(1, 500.0, false, false),
        ];
        assert_eq!(listed(&full_screen), [true, false, false]);
    }

    #[test]
    fn an_app_without_titles_is_listed_only_while_it_can_be_seen() {
        let apps = [
            traits(1, 600.0, false, true),
            traits(1, 1.0, false, true),
            traits(2, 500.0, false, false),
            traits(3, 600.0, true, true),
            traits(3, 117.0, false, true),
        ];
        assert_eq!(listed(&apps), [true, false, false, true, false]);
    }
}
