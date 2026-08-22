//! Screen capture through ScreenCaptureKit: displays, windows, recording and the cursor log.

mod cursor;
mod record;

use std::fmt;

use apple_cf::cg::Display as SystemDisplay;
use screencapturekit::error::SCError;
use screencapturekit::prelude::*;

pub use record::{Codec, Finished, RecordSettings, Recording};
pub use screencapturekit::cm::SCFrameStatus as FrameStatus;
pub use screencapturekit::prelude::{
    CGRect as Rect, CMSampleBuffer as Frame, CMSampleBufferSCExt as FrameExt,
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    safe fn CGPreflightScreenCaptureAccess() -> bool;
    safe fn CGRequestScreenCaptureAccess() -> bool;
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
    pub title: String,
}

/// Lists the normal windows on screen, front to back. Fails without screen recording permission.
pub fn windows() -> Result<Vec<Window>, Error> {
    let content = SCShareableContent::create()
        .with_on_screen_windows_only(true)
        .with_exclude_desktop_windows(true)
        .get()?;
    Ok(content
        .windows()
        .into_iter()
        // Other layers hold menus, the Dock and overlays.
        .filter(|source| source.window_layer() == 0)
        .filter_map(|source| {
            Some(Window {
                id: source.window_id(),
                app: source.owning_application()?.application_name(),
                title: source.title().unwrap_or_default(),
                source,
            })
        })
        .collect())
}

/// What to capture.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Display(&'a Display),
    Window(&'a Window),
}

impl Source<'_> {
    fn filter(self) -> Result<SCContentFilter, Error> {
        let filter = SCContentFilter::create();
        Ok(match self {
            Self::Display(display) => filter
                .with_display(&display.source)
                .with_excluding_windows(&[]),
            Self::Window(window) => filter.with_window(&window.source),
        }
        .build()?)
    }

    /// Two filters that show the same picture. Switching between them makes macOS send a frame
    /// even if the screen is still, which setting the same filter again does not.
    /// Not known for windows.
    fn refresh_filters(self) -> Result<Option<[SCContentFilter; 2]>, Error> {
        let Self::Display(display) = self else {
            return Ok(None);
        };
        let other = SCContentFilter::create()
            .with_display(&display.source)
            .with_excluding_applications(&[], &[])
            .build()?;
        Ok(Some([self.filter()?, other]))
    }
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

/// Creates a stream that captures `source` in 420v, without starting it.
fn open_stream(
    source: Source,
    settings: Settings,
    system_audio: bool,
    on_frame: impl Fn(Frame) + Send + Sync + 'static,
    on_error: impl Fn(SCError) + Send + Sync + 'static,
) -> Result<SCStream, Error> {
    let filter = source.filter()?;
    let (width, height) = settings.size.unwrap_or_else(|| match source {
        Source::Display(display) => (display.width, display.height),
        Source::Window(_) => {
            let size = filter.content_rect().size;
            let scale = f64::from(filter.point_pixel_scale());
            ((size.width * scale) as u32, (size.height * scale) as u32)
        }
    });
    let mut config = SCStreamConfiguration::new()
        // Video encoders need even sizes.
        .with_width(width & !1)
        .with_height(height & !1)
        .with_pixel_format(PixelFormat::YCbCr_420v)
        .with_fps(settings.fps)
        .with_queue_depth(settings.queue_depth)
        .with_shows_cursor(true);
    if system_audio {
        config = config
            .with_captures_audio(true)
            .with_sample_rate(48_000)
            .with_channel_count(2)
            .with_excludes_current_process_audio(true);
    }
    let mut stream = SCStream::new_with_delegate(&filter, &config, ErrorHandler::new(on_error))?;
    stream.add_output_handler(
        move |frame: Frame, _: SCStreamOutputType| on_frame(frame),
        SCStreamOutputType::Screen,
    )?;
    Ok(stream)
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
        let stream = open_stream(source, settings, false, on_frame, move |error| {
            on_error(error.into());
        })?;
        stream.start_capture()?;
        Ok(Self { stream })
    }

    /// Stops the capture and waits until macOS confirms it.
    pub fn stop(self) -> Result<(), Error> {
        Ok(self.stream.stop_capture()?)
    }
}
