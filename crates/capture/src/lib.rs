//! Screen capture through ScreenCaptureKit: displays, windows, areas and the cursor log.

use apple_cf::cg::Display as SystemDisplay;
use screencapturekit::prelude::*;

pub use screencapturekit::cm::SCFrameStatus as FrameStatus;
pub use screencapturekit::error::SCError as Error;
pub use screencapturekit::prelude::{CMSampleBuffer as Frame, CMSampleBufferSCExt as FrameExt};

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

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub fps: u32,
    /// Frames ScreenCaptureKit may have in flight, from 3 to 8. This sets most of the capture memory.
    pub queue_depth: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fps: 60,
            queue_depth: 4,
        }
    }
}

/// A running capture of one display.
pub struct Capture {
    stream: SCStream,
}

impl Capture {
    /// Starts capturing `display` at its full resolution in 420v.
    ///
    /// `on_frame` runs on the capture queue. Each frame it keeps takes a slot from the
    /// `queue_depth` pool, so it must drop frames quickly or capture stalls.
    /// `on_error` runs when macOS reports that it ended the capture. It does not always report it:
    /// if another process of the same app was also capturing, its exit ends this capture silently.
    pub fn start(
        display: &Display,
        settings: Settings,
        on_frame: impl Fn(Frame) + Send + Sync + 'static,
        on_error: impl Fn(Error) + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let filter = SCContentFilter::create()
            .with_display(&display.source)
            .with_excluding_windows(&[])
            .build()?;
        let config = SCStreamConfiguration::new()
            .with_width(display.width)
            .with_height(display.height)
            .with_pixel_format(PixelFormat::YCbCr_420v)
            .with_fps(settings.fps)
            .with_queue_depth(settings.queue_depth)
            .with_shows_cursor(true);
        let mut stream =
            SCStream::new_with_delegate(&filter, &config, ErrorHandler::new(on_error))?;
        stream.add_output_handler(
            move |frame: Frame, _: SCStreamOutputType| on_frame(frame),
            SCStreamOutputType::Screen,
        )?;
        stream.start_capture()?;
        Ok(Self { stream })
    }

    /// Stops the capture and waits until macOS confirms it.
    pub fn stop(self) -> Result<(), Error> {
        self.stream.stop_capture()
    }
}
