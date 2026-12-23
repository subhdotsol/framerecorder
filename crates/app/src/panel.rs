//! The floating controls. This only builds and updates views. Decisions are made in `app`.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, Message, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSDictionary, NSEdgeInsets, NSPoint, NSRect, NSSize, NSString, ns_string,
};

use crate::controller::State;
use crate::lang::{fill, t};
use crate::theme;

const MARGIN: f64 = 9.0;
const SPACING: f64 = 14.0;
/// Half the height of a single row, which makes it a pill.
const CORNER_RADIUS: f64 = 27.0;
const ICON_SIZE: f64 = 16.0;
/// The round button that starts and stops.
const RECORD_SIZE: f64 = 36.0;
const DIVIDER_HEIGHT: f64 = 24.0;
/// Longer names are cut.
const SOURCE_WIDTH: f64 = 190.0;
/// Longer messages wrap.
const MESSAGE_WIDTH: f64 = 340.0;
/// Distance from the bottom of the screen.
const BOTTOM: f64 = 60.0;

/// Everything the controls show.
pub struct View<'a> {
    pub state: State,
    pub has_permission: bool,
    pub seconds: u64,
    pub microphone: bool,
    pub system_audio: bool,
    pub camera: bool,
    /// Seconds before a recording starts.
    pub countdown: u64,
    pub message: Option<&'a str>,
    /// Whether the message is about a recording that can be played.
    pub has_recording: bool,
}

pub struct Panel {
    window: Retained<NSPanel>,
    content: Retained<NSStackView>,
    controls: Retained<NSStackView>,
    pub source: Retained<NSPopUpButton>,
    pub microphone: Retained<NSButton>,
    audio: Retained<NSButton>,
    pub camera: Retained<NSButton>,
    pub countdown: Retained<NSButton>,
    /// Only there while nothing is recorded.
    idle: Vec<Retained<NSView>>,
    pub options: Retained<NSButton>,
    time: Retained<NSTextField>,
    pause: Retained<NSButton>,
    resume: Retained<NSButton>,
    discard: Retained<NSButton>,
    cancel: Retained<NSButton>,
    stop: Retained<NSButton>,
    permission: Retained<NSStackView>,
    message_row: Retained<NSStackView>,
    message: Retained<NSTextField>,
    edit: Retained<NSButton>,
    show_all: Retained<NSButton>,
}

/// One of the system's own icons. `name` must exist in macOS 15.
pub fn symbol(name: &str, description: &str) -> Retained<NSImage> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        Some(&NSString::from_str(description)),
    )
    .unwrap_or_default()
}

/// Moves text away from the round end of the controls.
fn inset(left: f64) -> NSEdgeInsets {
    NSEdgeInsets {
        top: 0.0,
        left,
        bottom: 0.0,
        right: 0.0,
    }
}

/// A picture that is drawn when it is needed, sharp on every screen.
fn picture(side: f64, draw: impl Fn(NSRect) + 'static) -> Retained<NSImage> {
    let draw = RcBlock::new(move |rect: NSRect| {
        draw(rect);
        Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), false, &draw)
}

/// `part` of the size of `rect`, in its middle.
fn middle(rect: NSRect, part: f64) -> NSRect {
    let size = NSSize::new(rect.size.width * part, rect.size.height * part);
    let x = rect.origin.x + (rect.size.width - size.width) / 2.0;
    let y = rect.origin.y + (rect.size.height - size.height) / 2.0;
    NSRect::new(NSPoint::new(x, y), size)
}

/// A red circle with a white dot, or with a white square to stop.
fn record_image(is_stop: bool) -> Retained<NSImage> {
    let image = picture(RECORD_SIZE, move |rect| {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.87, 0.27, 0.25, 1.0).setFill();
        NSBezierPath::bezierPathWithOvalInRect(rect).fill();
        NSColor::whiteColor().setFill();
        if is_stop {
            let square = middle(rect, 0.34);
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(square, 2.5, 2.5).fill();
        } else {
            NSBezierPath::bezierPathWithOvalInRect(middle(rect, 0.4)).fill();
        }
    });
    let name = if is_stop { t("Stop") } else { t("Record") };
    image.setAccessibilityDescription(Some(&NSString::from_str(name)));
    image
}

/// A stopwatch with the seconds in it, tinted by its button.
fn countdown_image(seconds: u64) -> Retained<NSImage> {
    let image = picture(22.0, move |rect| {
        NSColor::blackColor().set();
        let face = NSRect::new(NSPoint::new(3.0, 1.0), NSSize::new(16.0, 16.0));
        let circle = NSBezierPath::bezierPathWithOvalInRect(face);
        circle.setLineWidth(1.6);
        circle.stroke();
        for (x, y, width, height) in [(8.5, 19.5, 5.0, 1.6), (10.2, 17.0, 1.6, 3.0)] {
            NSRectFill(NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)));
        }
        let text = NSString::from_str(&match seconds {
            0 => "–".into(),
            _ => seconds.to_string(),
        });
        // SAFETY: constants, with the type that AppKit documents for the key.
        unsafe {
            let size = if seconds < 10 { 10.0 } else { 8.5 };
            let font = NSFont::systemFontOfSize_weight(size, NSFontWeightBold);
            let attributes = NSDictionary::from_slices(&[NSFontAttributeName], &[font.as_ref()]);
            let size = text.sizeWithAttributes(Some(&attributes));
            let x = rect.size.width / 2.0 - size.width / 2.0;
            let y = 9.0 - size.height / 2.0;
            text.drawAtPoint_withAttributes(NSPoint::new(x, y), Some(&attributes));
        }
    });
    image.setTemplate(true);
    let text = fill(t("Countdown {}"), &[&seconds.to_string()]);
    image.setAccessibilityDescription(Some(&NSString::from_str(&text)));
    image
}

/// A thin line between two groups of controls.
fn divider(mtm: MainThreadMarker) -> Retained<NSView> {
    let line = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
    line.setWantsLayer(true);
    if let Some(layer) = line.layer() {
        let color = NSColor::colorWithWhite_alpha(1.0, 0.12);
        layer.setBackgroundColor(Some(&color.CGColor()));
    }
    line.widthAnchor()
        .constraintEqualToConstant(1.0)
        .setActive(true);
    line.heightAnchor()
        .constraintEqualToConstant(DIVIDER_HEIGHT)
        .setActive(true);
    line
}

/// A symbol for a button without a title, which needs to be larger.
pub fn icon_symbol(name: &str, description: &str) -> Retained<NSImage> {
    // SAFETY: a constant.
    let weight = unsafe { NSFontWeightMedium };
    let size = NSImageSymbolConfiguration::configurationWithPointSize_weight(ICON_SIZE, weight);
    let image = symbol(name, description);
    image.imageWithSymbolConfiguration(&size).unwrap_or(image)
}

/// `83` becomes `1:23`.
pub fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn stack(
    views: &[&NSView],
    orientation: NSUserInterfaceLayoutOrientation,
    mtm: MainThreadMarker,
) -> Retained<NSStackView> {
    let stack = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm);
    stack.setOrientation(orientation);
    stack.setSpacing(SPACING);
    stack
}

impl Panel {
    /// `target` receives the actions of all controls.
    pub fn new(target: &AnyObject, mtm: MainThreadMarker) -> Self {
        let button = |title: &str, image: Option<&NSImage>, action: Sel| {
            let title = NSString::from_str(title);
            // SAFETY: `target` implements every action used here, and lives as long as the app.
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(&title, Some(target), Some(action), mtm)
            };
            if let Some(image) = image {
                button.setImage(Some(image));
                button.setImagePosition(NSCellImagePosition::ImageLeading);
            }
            button
        };
        let icon = |image: &NSImage, tip: &str, action: Sel| {
            // SAFETY: see above.
            let button = unsafe {
                NSButton::buttonWithImage_target_action(image, Some(target), Some(action), mtm)
            };
            button.setBordered(false);
            button.setToolTip(Some(&NSString::from_str(tip)));
            button
        };
        let row = NSUserInterfaceLayoutOrientation::Horizontal;
        // SAFETY: a constant.
        let weight = unsafe { NSFontWeightMedium };

        let close = icon(
            &symbol("xmark", t("Hide controls")),
            t("Hide controls. They stay in the menu bar."),
            sel!(toggleControls:),
        );
        close.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        let source =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        source.setToolTip(Some(&NSString::from_str(t("What to record"))));
        // SAFETY: see above.
        unsafe {
            source.setTarget(Some(target));
            source.setAction(Some(sel!(chooseSource:)));
        }
        source.setBordered(false);
        source.setFont(Some(&NSFont::systemFontOfSize_weight(14.0, weight)));
        if let Some(cell) = source.cell()
            && let Ok(cell) = cell.downcast::<NSPopUpButtonCell>()
        {
            cell.setArrowPosition(NSPopUpArrowPosition::NoArrow);
            cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        }
        source
            .widthAnchor()
            .constraintLessThanOrEqualToConstant(SOURCE_WIDTH)
            .setActive(true);
        let microphone = icon(
            &icon_symbol("mic.fill", t("Microphone")),
            t("Microphone"),
            sel!(showMicrophones:),
        );
        let audio = icon(
            &icon_symbol("speaker.wave.2.fill", t("System audio")),
            t("Record the sound of the Mac"),
            sel!(toggleAudio:),
        );
        let camera = icon(
            &icon_symbol("video.fill", t("Camera")),
            t("Camera"),
            sel!(showCameras:),
        );
        let countdown = icon(&countdown_image(0), t("Countdown"), sel!(showCountdowns:));
        let home = icon(
            &icon_symbol("house.fill", t("Library")),
            t("Library"),
            sel!(showRecordings:),
        );
        home.setContentTintColor(Some(&NSColor::labelColor()));
        let options = icon(
            &icon_symbol("ellipsis.circle", t("Options")),
            t("Options"),
            sel!(showOptions:),
        );
        options.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        let record = icon(&record_image(false), t("Record"), sel!(toggleRecording:));

        let time = NSTextField::labelWithString(ns_string!("0:00"), mtm);
        time.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
            15.0, weight,
        )));
        let pause = icon(
            &icon_symbol("pause.fill", t("Pause")),
            t("Pause"),
            sel!(togglePause:),
        );
        let resume = icon(
            &icon_symbol("play.fill", t("Resume")),
            t("Resume"),
            sel!(togglePause:),
        );
        let discard = icon(
            &icon_symbol("trash", t("Discard")),
            t("Stop and move this recording to the Trash"),
            sel!(discardRecording:),
        );
        let cancel = button(t("Cancel"), None, sel!(stopRecording:));
        let stop = icon(&record_image(true), t("Stop"), sel!(stopRecording:));

        let ask = NSString::from_str(t("Allow screen recording to start."));
        let ask = NSTextField::labelWithString(&ask, mtm);
        let settings = button(t("Open Settings"), None, sel!(openSettings:));
        let reopen = button(t("Reopen"), None, sel!(reopen:));
        reopen.setToolTip(Some(&NSString::from_str(t(
            "macOS applies the permission after the app starts again",
        ))));
        let permission = stack(&[&ask, &settings, &reopen], row, mtm);

        let (first, second) = (divider(mtm), divider(mtm));
        let controls: [&NSView; 18] = [
            &record,
            &stop,
            &source,
            &permission,
            &time,
            &first,
            &microphone,
            &audio,
            &camera,
            &countdown,
            &pause,
            &resume,
            &discard,
            &cancel,
            &second,
            &home,
            &options,
            &close,
        ];
        let idle: [&NSView; 9] = [
            &record,
            &source,
            &first,
            &microphone,
            &audio,
            &camera,
            &countdown,
            &home,
            &options,
        ];
        let idle = idle.map(|view| view.retain()).into();
        let controls = stack(&controls, row, mtm);
        controls
            .heightAnchor()
            .constraintEqualToConstant(RECORD_SIZE)
            .setActive(true);

        let message = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        message.setTextColor(Some(&NSColor::secondaryLabelColor()));
        message.setPreferredMaxLayoutWidth(MESSAGE_WIDTH);
        message.setContentCompressionResistancePriority_forOrientation(
            NSLayoutPriorityRequired,
            NSLayoutConstraintOrientation::Horizontal,
        );
        let edit = button(t("Edit"), None, sel!(editLast:));
        let show_all = button(t("Library"), None, sel!(showRecordings:));
        let message_row = stack(&[&message, &edit, &show_all], row, mtm);
        message_row.setEdgeInsets(inset(MARGIN));

        let content = stack(
            &[&controls, &message_row],
            NSUserInterfaceLayoutOrientation::Vertical,
            mtm,
        );
        content.setAlignment(NSLayoutAttribute::Leading);
        content.setEdgeInsets(NSEdgeInsets {
            top: MARGIN,
            left: MARGIN,
            bottom: MARGIN,
            right: 2.0 * MARGIN,
        });
        content.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        content.setTranslatesAutoresizingMaskIntoConstraints(true);

        let background = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        background.setWantsLayer(true);
        if let Some(layer) = background.layer() {
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(0.1, 0.1, 0.11, 1.0);
            layer.setBackgroundColor(Some(&color.CGColor()));
            layer.setCornerRadius(CORNER_RADIUS);
            let edge = NSColor::colorWithWhite_alpha(1.0, 0.1);
            layer.setBorderColor(Some(&edge.CGColor()));
            layer.setBorderWidth(1.0);
        }
        background.addSubview(&content);

        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            NSRect::ZERO,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setTitle(ns_string!("Frame Recorder"));
        // Dark over every background, like the controls of a video.
        window.setAppearance(theme::dark().as_deref());
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(true);
        window.setContentView(Some(&background));
        window.setLevel(NSFloatingWindowLevel);
        // Clicking a button must not take the keyboard from the user's window.
        window.setBecomesKeyOnlyIfNeeded(true);
        window.setHidesOnDeactivate(false);
        window.setMovableByWindowBackground(true);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        // SAFETY: we own the window, so closing it must not free it.
        unsafe { window.setReleasedWhenClosed(false) };

        Self {
            window,
            content,
            controls,
            source,
            microphone,
            audio,
            camera,
            countdown,
            idle,
            options,
            time,
            pause,
            resume,
            discard,
            cancel,
            stop,
            permission,
            message_row,
            message,
            edit,
            show_all,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.window.isVisible()
    }

    pub fn show(&self) {
        // Without activating the app, so that the user's window stays in front.
        self.window.orderFrontRegardless();
    }

    pub fn hide(&self) {
        self.window.orderOut(None);
    }

    /// Opens `menu` right above `button`.
    pub fn open_menu(&self, menu: &NSMenu, button: &NSButton) {
        // A menu opens downwards, so it starts at its own height.
        let y = button.bounds().size.height + MARGIN + menu.size().height;
        let y = if button.isFlipped() {
            button.bounds().size.height - y
        } else {
            y
        };
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, y), Some(button));
    }

    /// Moves the controls to the bottom center of the main screen.
    pub fn place(&self, mtm: MainThreadMarker) {
        if let Some(screen) = NSScreen::mainScreen(mtm) {
            let area = screen.visibleFrame();
            let x = area.origin.x + (area.size.width - self.window.frame().size.width) / 2.0;
            let origin = NSPoint::new(x, area.origin.y + BOTTOM);
            self.window.setFrameOrigin(origin);
        }
    }

    /// Takes the place of `old`, which goes away.
    pub fn replace(&self, old: &Self) {
        let (area, size) = (old.window.frame(), self.window.frame().size);
        let x = area.mid().x - size.width / 2.0;
        self.window
            .setFrameOrigin(NSPoint::new(x.round(), area.origin.y));
        if old.is_visible() {
            self.show();
        }
        old.hide();
    }

    /// Whether some screen shows the controls. Not so after their screen was disconnected.
    pub fn is_on_screen(&self) -> bool {
        self.window.screen().is_some()
    }

    pub fn set_time(&self, seconds: u64) {
        self.time
            .setStringValue(&NSString::from_str(&clock(seconds)));
        self.time.setTextColor(Some(&NSColor::labelColor()));
    }

    /// Shows that something was taken note of, until the next second.
    pub fn flash(&self) {
        self.time.setTextColor(Some(&NSColor::controlAccentColor()));
    }

    pub fn update(&self, view: &View) {
        let is_idle = view.state == State::Idle && view.has_permission;
        let is_running = matches!(view.state, State::Recording | State::Paused);
        self.permission
            .setHidden(view.has_permission || view.state != State::Idle);
        for control in &self.idle {
            control.setHidden(!is_idle);
        }
        for control in [&self.discard, &self.stop] {
            control.setHidden(!is_running);
        }
        let starts_round = is_idle || is_running;
        self.controls
            .setEdgeInsets(inset(if starts_round { 0.0 } else { MARGIN }));
        self.pause.setHidden(view.state != State::Recording);
        self.resume.setHidden(view.state != State::Paused);
        self.cancel
            .setHidden(!matches!(view.state, State::Countdown(_)));
        self.time.setHidden(view.state == State::Idle);
        match view.state {
            State::Countdown(seconds) => {
                let text = fill(t("Recording in {}"), &[&seconds.to_string()]);
                self.time.setStringValue(&NSString::from_str(&text));
            }
            State::Starting => self
                .time
                .setStringValue(&NSString::from_str(t("Starting…"))),
            State::Saving => self.time.setStringValue(&NSString::from_str(t("Saving…"))),
            _ => self.set_time(view.seconds),
        }
        let color = if view.state == State::Paused {
            NSColor::secondaryLabelColor()
        } else {
            NSColor::labelColor()
        };
        self.time.setTextColor(Some(&color));

        for (button, is_on, on, off) in [
            (
                &self.microphone,
                view.microphone,
                ("mic.fill", t("Microphone on")),
                ("mic.slash.fill", t("Microphone off")),
            ),
            (
                &self.audio,
                view.system_audio,
                ("speaker.wave.2.fill", t("System audio on")),
                ("speaker.slash.fill", t("System audio off")),
            ),
            (
                &self.camera,
                view.camera,
                ("video.fill", t("Camera on")),
                ("video.slash.fill", t("Camera off")),
            ),
        ] {
            let ((name, state), color) = if is_on {
                (on, NSColor::controlAccentColor())
            } else {
                (off, NSColor::secondaryLabelColor())
            };
            button.setImage(Some(&icon_symbol(name, state)));
            button.setContentTintColor(Some(&color));
        }

        let color = if view.countdown > 0 {
            NSColor::controlAccentColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        self.countdown
            .setImage(Some(&countdown_image(view.countdown)));
        self.countdown.setContentTintColor(Some(&color));

        self.message_row.setHidden(view.message.is_none());
        self.message
            .setStringValue(&NSString::from_str(view.message.unwrap_or_default()));
        self.edit.setHidden(!view.has_recording);
        self.show_all.setHidden(!view.has_recording);
        self.fit();
    }

    /// Resizes the window around its controls. The bottom center stays in place.
    pub fn fit(&self) {
        // Hidden and shown controls only count after a layout.
        self.content.layoutSubtreeIfNeeded();
        // The stack itself leaves out the margin next to its widest row.
        let rows = self.content.arrangedSubviews();
        let rows = rows.iter().filter(|row| !row.isHidden());
        let width = rows.map(|row| row.fittingSize().width).fold(0.0, f64::max);
        let size = NSSize::new(width + 3.0 * MARGIN, self.content.fittingSize().height);
        let old = self.window.frame();
        let x = old.origin.x + (old.size.width - size.width) / 2.0;
        let origin = NSPoint::new(x.round(), old.origin.y);
        let size = NSSize::new(size.width.ceil(), size.height.ceil());
        self.window
            .setFrame_display(NSRect::new(origin, size), true);
        self.window.invalidateShadow();
    }
}
