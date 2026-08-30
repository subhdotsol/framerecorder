//! The floating controls. This only builds and updates views. Decisions are made in `app`.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSEdgeInsets, NSPoint, NSRect, NSSize, NSString, ns_string};

use crate::controller::State;

const MARGIN: f64 = 12.0;
const SPACING: f64 = 10.0;
const CORNER_RADIUS: f64 = 14.0;
const ICON_SIZE: f64 = 15.0;
const SOURCE_WIDTH: f64 = 220.0;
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
    pub show_pointer: bool,
    pub message: Option<&'a str>,
    /// Whether the message is about a recording that can be played.
    pub has_recording: bool,
}

pub struct Panel {
    window: Retained<NSPanel>,
    content: Retained<NSStackView>,
    pub source: Retained<NSPopUpButton>,
    microphone: Retained<NSButton>,
    audio: Retained<NSButton>,
    pointer: Retained<NSButton>,
    options: Retained<NSButton>,
    record: Retained<NSButton>,
    time: Retained<NSTextField>,
    pause: Retained<NSButton>,
    resume: Retained<NSButton>,
    discard: Retained<NSButton>,
    cancel: Retained<NSButton>,
    stop: Retained<NSButton>,
    permission: Retained<NSStackView>,
    message_row: Retained<NSStackView>,
    message: Retained<NSTextField>,
    play: Retained<NSButton>,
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

/// A symbol that stays red on a normal button, which ignores tints.
fn red_symbol(name: &str) -> Retained<NSImage> {
    let red = NSColor::systemRedColor();
    let color = NSImageSymbolConfiguration::configurationWithHierarchicalColor(&red);
    let image = symbol(name, "");
    image.imageWithSymbolConfiguration(&color).unwrap_or(image)
}

/// A symbol for a button without a title, which needs to be larger.
fn icon_symbol(name: &str, description: &str) -> Retained<NSImage> {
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

        let close = icon(
            &symbol("xmark", "Hide controls"),
            "Hide controls. They stay available in the menu bar.",
            sel!(toggleControls:),
        );
        close.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        let source =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        source.setToolTip(Some(ns_string!("What to record")));
        // SAFETY: see above.
        unsafe {
            source.setTarget(Some(target));
            source.setAction(Some(sel!(chooseSource:)));
        }
        source
            .widthAnchor()
            .constraintEqualToConstant(SOURCE_WIDTH)
            .setActive(true);
        let microphone = icon(
            &icon_symbol("mic.fill", "Microphone"),
            "Record the microphone",
            sel!(toggleMicrophone:),
        );
        let audio = icon(
            &icon_symbol("speaker.wave.2.fill", "System audio"),
            "Record the sound of the Mac",
            sel!(toggleAudio:),
        );
        let pointer = icon(
            &icon_symbol("cursorarrow", "Pointer"),
            "Show the pointer in the video",
            sel!(togglePointer:),
        );
        let options = icon(
            &icon_symbol("ellipsis.circle", "Options"),
            "Options",
            sel!(showOptions:),
        );
        options.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        let record = button(
            "Record",
            Some(&red_symbol("record.circle.fill")),
            sel!(toggleRecording:),
        );

        let time = NSTextField::labelWithString(ns_string!("0:00"), mtm);
        // SAFETY: a constant.
        let weight = unsafe { NSFontWeightMedium };
        time.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
            15.0, weight,
        )));
        let pause = button("Pause", Some(&symbol("pause.fill", "")), sel!(togglePause:));
        let resume = button("Resume", Some(&symbol("play.fill", "")), sel!(togglePause:));
        let discard = icon(
            &icon_symbol("trash", "Discard"),
            "Stop and move this recording to the Trash",
            sel!(discardRecording:),
        );
        let cancel = button("Cancel", None, sel!(stopRecording:));
        let stop = button("Stop", Some(&red_symbol("stop.fill")), sel!(stopRecording:));

        let ask = NSTextField::labelWithString(ns_string!("Allow screen recording to start."), mtm);
        let settings = button("Open Settings", None, sel!(openSettings:));
        let reopen = button("Reopen", None, sel!(reopen:));
        reopen.setToolTip(Some(ns_string!(
            "macOS applies the permission after the app starts again"
        )));
        let permission = stack(&[&ask, &settings, &reopen], row, mtm);

        let controls: [&NSView; 14] = [
            &close,
            &source,
            &microphone,
            &audio,
            &pointer,
            &options,
            &record,
            &time,
            &pause,
            &resume,
            &discard,
            &stop,
            &cancel,
            &permission,
        ];
        let controls = stack(&controls, row, mtm);

        let message = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        message.setTextColor(Some(&NSColor::secondaryLabelColor()));
        message.setPreferredMaxLayoutWidth(MESSAGE_WIDTH);
        message.setContentCompressionResistancePriority_forOrientation(
            NSLayoutPriorityRequired,
            NSLayoutConstraintOrientation::Horizontal,
        );
        let play = button("Play", None, sel!(playLast:));
        let show_all = button("Recordings", None, sel!(showRecordings:));
        let message_row = stack(&[&message, &play, &show_all], row, mtm);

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
            right: MARGIN,
        });
        content.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        content.setTranslatesAutoresizingMaskIntoConstraints(true);

        let background =
            NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), NSRect::ZERO);
        background.setMaterial(NSVisualEffectMaterial::HUDWindow);
        background.setState(NSVisualEffectState::Active);
        background.setWantsLayer(true);
        if let Some(layer) = background.layer() {
            layer.setCornerRadius(CORNER_RADIUS);
            layer.setMasksToBounds(true);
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
            source,
            microphone,
            audio,
            pointer,
            options,
            record,
            time,
            pause,
            resume,
            discard,
            cancel,
            stop,
            permission,
            message_row,
            message,
            play,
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

    /// Opens `menu` right above the options button.
    pub fn open_options(&self, menu: &NSMenu) {
        let above = NSPoint::new(0.0, self.options.bounds().size.height + MARGIN);
        menu.popUpMenuPositioningItem_atLocation_inView(None, above, Some(&self.options));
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

    /// Whether some screen shows the controls. Not so after their screen was disconnected.
    pub fn is_on_screen(&self) -> bool {
        self.window.screen().is_some()
    }

    pub fn set_time(&self, seconds: u64) {
        self.time
            .setStringValue(&NSString::from_str(&clock(seconds)));
    }

    pub fn update(&self, view: &View) {
        let is_idle = view.state == State::Idle && view.has_permission;
        let is_running = matches!(view.state, State::Recording | State::Paused);
        self.permission
            .setHidden(view.has_permission || view.state != State::Idle);
        for control in [
            &self.microphone,
            &self.audio,
            &self.pointer,
            &self.options,
            &self.record,
        ] {
            control.setHidden(!is_idle);
        }
        self.source.setHidden(!is_idle);
        for control in [&self.discard, &self.stop] {
            control.setHidden(!is_running);
        }
        self.pause.setHidden(view.state != State::Recording);
        self.resume.setHidden(view.state != State::Paused);
        self.cancel
            .setHidden(!matches!(view.state, State::Countdown(_)));
        self.time.setHidden(view.state == State::Idle);
        match view.state {
            State::Countdown(seconds) => {
                let text = format!("Recording in {seconds}");
                self.time.setStringValue(&NSString::from_str(&text));
            }
            State::Starting => self.time.setStringValue(ns_string!("Starting…")),
            State::Saving => self.time.setStringValue(ns_string!("Saving…")),
            _ => self.set_time(view.seconds),
        }
        let color = if view.state == State::Paused {
            NSColor::secondaryLabelColor()
        } else {
            NSColor::labelColor()
        };
        self.time.setTextColor(Some(&color));

        for (button, is_on, what, on, off) in [
            (
                &self.microphone,
                view.microphone,
                "Microphone",
                "mic.fill",
                "mic.slash.fill",
            ),
            (
                &self.audio,
                view.system_audio,
                "System audio",
                "speaker.wave.2.fill",
                "speaker.slash.fill",
            ),
            (
                &self.pointer,
                view.show_pointer,
                "Pointer",
                "cursorarrow",
                "cursorarrow.slash",
            ),
        ] {
            let (name, state, color) = if is_on {
                (on, "on", NSColor::controlAccentColor())
            } else {
                (off, "off", NSColor::secondaryLabelColor())
            };
            button.setImage(Some(&icon_symbol(name, &format!("{what} {state}"))));
            button.setContentTintColor(Some(&color));
        }

        self.message_row.setHidden(view.message.is_none());
        self.message
            .setStringValue(&NSString::from_str(view.message.unwrap_or_default()));
        self.play.setHidden(!view.has_recording);
        self.show_all.setHidden(!view.has_recording);
        self.fit();
    }

    /// Resizes the window around its controls. The bottom center stays in place.
    fn fit(&self) {
        // Hidden and shown controls only count after a layout.
        self.content.layoutSubtreeIfNeeded();
        // The stack itself leaves out the margin next to its widest row.
        let rows = self.content.arrangedSubviews();
        let rows = rows.iter().filter(|row| !row.isHidden());
        let width = rows.map(|row| row.fittingSize().width).fold(0.0, f64::max);
        let size = NSSize::new(width + 2.0 * MARGIN, self.content.fittingSize().height);
        let old = self.window.frame();
        let x = old.origin.x + (old.size.width - size.width) / 2.0;
        let origin = NSPoint::new(x.round(), old.origin.y);
        let size = NSSize::new(size.width.ceil(), size.height.ceil());
        self.window
            .setFrame_display(NSRect::new(origin, size), true);
        self.window.invalidateShadow();
    }
}
