//! The library: all recordings as cards, to find, edit, play, rename and delete them.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use editor::samples;
use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class,
    msg_send, sel,
};
use objc2_app_kit::*;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;
use objc2_foundation::{
    NSArray, NSEdgeInsets, NSIndexPath, NSInteger, NSNotification, NSObject, NSPoint, NSRect,
    NSSet, NSSize, NSString, NSURL, ns_string,
};

use objc2_quartz_core::{CAMediaTiming, CATransition, kCAGravityResizeAspectFill};

use crate::controller::sentence;
use crate::lang::{fill, later, t};
use crate::library::{self, Entry};
use crate::panel::{clock, symbol};
use crate::rail::Rail;
use crate::settings::Settings;
use crate::studio::Studio;
pub use crate::theme::{accent, color_view, grey};
use crate::theme::{color_edge, white};

/// Also has room for the editor.
const SIZE: NSSize = NSSize::new(1240.0, 780.0);
const MIN_SIZE: NSSize = NSSize::new(760.0, 460.0);
const SIDEBAR: f64 = 190.0;
const MARGIN: f64 = 14.0;
const PADDING: f64 = 28.0;
const CARD: NSSize = NSSize::new(248.0, 196.0);
const PICTURE_HEIGHT: f64 = 140.0;
/// The side of the button that deletes a card.
const TRASH: f64 = 28.0;
const CORNER: f64 = 10.0;
/// The longer side of a card's picture in pixels.
const PICTURE_SIZE: f64 = 520.0;
const DAY: u64 = 24 * 60 * 60;
const CARD_ID: &str = "card";
/// Seconds in which the page changes.
const FADE: f64 = 0.18;
/// The pages, by their place in the sidebar.
const HOME: usize = 0;
const SETTINGS: usize = 2;

const FILTERS: [(&str, Option<u64>); 3] = [
    (later("All"), None),
    (later("Last 7 days"), Some(7 * DAY)),
    (later("Last 30 days"), Some(30 * DAY)),
];
const ORDERS: [&str; 5] = [
    later("Newest"),
    later("Oldest"),
    later("Name"),
    later("Longest"),
    later("Largest"),
];

pub fn label(
    text: &str,
    size: f64,
    is_bold: bool,
    white: f64,
    mtm: MainThreadMarker,
) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    // SAFETY: constants.
    let weight = unsafe {
        if is_bold {
            NSFontWeightSemibold
        } else {
            NSFontWeightRegular
        }
    };
    label.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight)));
    label.setTextColor(Some(&grey(white)));
    label
}

/// An icon with some space around it, which buttons do not leave themselves.
fn spaced(icon: &NSImage) -> Retained<NSImage> {
    const LEFT: f64 = 8.0;
    const RIGHT: f64 = 7.0;
    let (size, icon) = (icon.size(), icon.retain());
    let draw = RcBlock::new(move |_: NSRect| {
        icon.drawInRect(NSRect::new(NSPoint::new(LEFT, 0.0), size));
        Bool::YES
    });
    let size = NSSize::new(LEFT + size.width + RIGHT, size.height);
    let image = NSImage::imageWithSize_flipped_drawingHandler(size, false, &draw);
    image.setTemplate(true);
    image
}

/// Keeps `view` at these distances from the edges of `parent`: top, left, bottom, right.
pub fn pin(view: &NSView, parent: &NSView, [top, left, bottom, right]: [f64; 4]) {
    view.setTranslatesAutoresizingMaskIntoConstraints(false);
    parent.addSubview(view);
    let constraints = [
        view.topAnchor()
            .constraintEqualToAnchor_constant(&parent.topAnchor(), top),
        view.leadingAnchor()
            .constraintEqualToAnchor_constant(&parent.leadingAnchor(), left),
        view.bottomAnchor()
            .constraintEqualToAnchor_constant(&parent.bottomAnchor(), -bottom),
        view.trailingAnchor()
            .constraintEqualToAnchor_constant(&parent.trailingAnchor(), -right),
    ];
    NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints));
}

/// A window without a title bar.
fn plain_window(
    title: &str,
    content: &NSView,
    size: NSSize,
    min_size: NSSize,
    mtm: MainThreadMarker,
) -> Retained<NSWindow> {
    // SAFETY: closing the window does not free it, which is set below.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::ZERO, size),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable
                | NSWindowStyleMask::FullSizeContentView,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str(title));
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setTitlebarAppearsTransparent(true);
    window.setBackgroundColor(Some(&grey(0.03)));
    window.setMovableByWindowBackground(true);
    window.setContentView(Some(content));
    window.setContentMinSize(min_size);
    // SAFETY: we own the window, so closing it must not free it.
    unsafe { window.setReleasedWhenClosed(false) };
    window.center();
    window
}

struct CardViews {
    picture: Retained<NSView>,
    length: Retained<NSTextField>,
    name: Retained<NSTextField>,
    details: Retained<NSTextField>,
    trash: Retained<NSButton>,
}

define_class!(
    #[unsafe(super(NSCollectionViewItem))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderCard"]
    #[ivars = OnceCell<CardViews>]
    struct Card;

    impl Card {
        // The collection view creates its cards itself, with this initializer.
        #[unsafe(method_id(initWithNibName:bundle:))]
        fn init(
            this: Allocated<Self>,
            name: Option<&NSString>,
            bundle: Option<&AnyObject>,
        ) -> Option<Retained<Self>> {
            let this = this.set_ivars(OnceCell::new());
            // SAFETY: the same method of the superclass, with the same arguments.
            unsafe { msg_send![super(this), initWithNibName: name, bundle: bundle] }
        }

        #[unsafe(method(loadView))]
        fn load_view(&self) {
            self.build();
        }

        #[unsafe(method(setSelected:))]
        fn set_selected(&self, is_selected: bool) {
            // SAFETY: the method of the superclass with the same argument.
            let _: () = unsafe { msg_send![super(self), setSelected: is_selected] };
            self.show_border(is_selected);
        }
    }
);

impl Card {
    fn show_border(&self, is_selected: bool) {
        let view = self.view();
        let color = if is_selected { accent() } else { grey(0.17) };
        color_edge(&view, &color);
        if let Some(layer) = view.layer() {
            layer.setBorderWidth(if is_selected { 2.0 } else { 1.0 });
        }
    }

    fn build(&self) {
        let mtm = self.mtm();
        let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, CARD));
        color_view(&view, &grey(0.14), CORNER);
        if let Some(layer) = view.layer() {
            layer.setMasksToBounds(true);
        }
        let area = NSRect::new(
            NSPoint::new(0.0, CARD.height - PICTURE_HEIGHT),
            NSSize::new(CARD.width, PICTURE_HEIGHT),
        );
        let picture = NSView::initWithFrame(NSView::alloc(mtm), area);
        color_view(&picture, &grey(0.04), 0.0);
        if let Some(layer) = picture.layer() {
            layer.setMasksToBounds(true);
        }
        view.addSubview(&picture);

        let length = label("", 11.0, true, 1.0, mtm);
        length.setAlignment(NSTextAlignment::Center);
        length.setTextColor(Some(&white()));
        color_view(&length, &NSColor::colorWithWhite_alpha(0.0, 0.7), 4.0);
        view.addSubview(&length);

        let name = label("", 13.0, true, 0.95, mtm);
        name.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        name.setFrame(NSRect::new(
            NSPoint::new(8.0, 28.0),
            NSSize::new(CARD.width - TRASH - 20.0, 18.0),
        ));
        view.addSubview(&name);
        let details = label("", 11.0, false, 0.55, mtm);
        details.setFrame(NSRect::new(
            NSPoint::new(8.0, 10.0),
            NSSize::new(CARD.width - TRASH - 20.0, 15.0),
        ));
        view.addSubview(&details);
        // `Home` makes itself the target.
        // SAFETY: `trashRecording:` takes the button.
        let trash = unsafe {
            NSButton::buttonWithImage_target_action(
                &symbol("trash", t("Move to Trash")),
                None,
                Some(sel!(trashRecording:)),
                mtm,
            )
        };
        trash.setBordered(false);
        trash.setContentTintColor(Some(&grey(0.6)));
        trash.setToolTip(Some(&NSString::from_str(t("Move to Trash"))));
        trash.setFrame(NSRect::new(
            NSPoint::new(CARD.width - TRASH - 6.0, 14.0),
            NSSize::new(TRASH, TRASH),
        ));
        view.addSubview(&trash);
        self.setView(&view);
        let _ = self.ivars().set(CardViews {
            picture,
            length,
            name,
            details,
            trash,
        });
    }

    fn show(&self, entry: &Entry, picture: Option<&NSImage>) {
        self.show_border(self.isSelected());
        let Some(views) = self.ivars().get() else {
            return;
        };
        if let Some(layer) = views.picture.layer() {
            // Fills the card, whatever shape the recording has.
            // SAFETY: an image is a valid content of a layer.
            unsafe {
                layer.setContentsGravity(kCAGravityResizeAspectFill);
                layer.setContents(picture.map(|picture| -> &AnyObject { picture }));
            }
        }
        views.name.setStringValue(&NSString::from_str(&entry.name));
        let text = format!(
            "{}  ·  {}",
            library::format_date(entry.created),
            megabytes(entry.size)
        );
        views.details.setStringValue(&NSString::from_str(&text));
        let length = entry.length.map_or(String::new(), |l| clock(l.as_secs()));
        views.length.setHidden(length.is_empty());
        views.length.setStringValue(&NSString::from_str(&length));
        let width = views.length.fittingSize().width + 8.0;
        let origin = NSPoint::new(CARD.width - width - 8.0, CARD.height - PICTURE_HEIGHT + 8.0);
        views
            .length
            .setFrame(NSRect::new(origin, NSSize::new(width, 16.0)));
        self.view()
            .setToolTip(Some(&NSString::from_str(&entry.name)));
    }
}

pub struct Ivars {
    /// All recordings, and the ones that match the search and the filter.
    all: RefCell<Vec<Entry>>,
    shown: RefCell<Vec<Entry>>,
    filter: Cell<usize>,
    /// Nothing means that it is being made.
    pictures: RefCell<HashMap<PathBuf, Option<Retained<NSImage>>>>,
    /// Pictures are made one after the other, not all at once.
    queue: DispatchRetained<DispatchQueue>,
    settings: Retained<Settings>,
    is_in_settings: Cell<bool>,
    /// How far the recordings are scrolled, while the editor is shown instead of them.
    scrolled: Cell<Option<NSPoint>>,
    /// Built again for another language.
    views: RefCell<Option<Rc<Views>>>,
}

struct Views {
    window: Retained<NSWindow>,
    /// Everything in the window, while it does not show the editor.
    whole: Retained<NSView>,
    rail: Retained<Rail>,
    /// Holds the recordings or the settings.
    content: Retained<NSView>,
    recordings: Retained<NSView>,
    grid: Retained<NSCollectionView>,
    count: Retained<NSTextField>,
    search: Retained<NSSearchField>,
    order: Retained<NSPopUpButton>,
    filters: Vec<Retained<NSButton>>,
    empty: Retained<NSStackView>,
    empty_title: Retained<NSTextField>,
    empty_text: Retained<NSTextField>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderHome"]
    #[ivars = Ivars]
    pub struct Home;

    unsafe impl NSObjectProtocol for Home {}

    unsafe impl NSWindowDelegate for Home {
        // Files may have changed in the meantime.
        #[unsafe(method(windowDidBecomeKey:))]
        fn did_become_key(&self, _: &NSNotification) {
            self.reload();
            // So may permissions and devices.
            self.ivars().settings.refresh();
        }

        #[unsafe(method(windowDidResignKey:))]
        fn did_resign_key(&self, _: &NSNotification) {
            self.ivars().settings.stop_waiting();
        }

        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn did_change_occlusion(&self, _: &NSNotification) {
            self.ivars().settings.play_previews();
        }

        #[unsafe(method(windowWillClose:))]
        fn will_close(&self, _: &NSNotification) {
            self.clear();
            crate::app::on_main(|app| app.windows_changed());
        }
    }

    unsafe impl NSControlTextEditingDelegate for Home {
        #[unsafe(method(controlTextDidChange:))]
        fn text_did_change(&self, _: &NSNotification) {
            self.filter();
        }
    }

    unsafe impl NSTextFieldDelegate for Home {}

    unsafe impl NSSearchFieldDelegate for Home {}

    unsafe impl NSCollectionViewDataSource for Home {
        #[unsafe(method(collectionView:numberOfItemsInSection:))]
        fn number_of_items(&self, _: &NSCollectionView, _: NSInteger) -> NSInteger {
            self.ivars().shown.borrow().len() as NSInteger
        }

        #[unsafe(method_id(collectionView:itemForRepresentedObjectAtIndexPath:))]
        fn item(&self, grid: &NSCollectionView, path: &NSIndexPath) -> Retained<NSCollectionViewItem> {
            let item = grid.makeItemWithIdentifier_forIndexPath(&NSString::from_str(CARD_ID), path);
            if let Some(card) = item.downcast_ref::<Card>()
                && let Some(entry) = self.ivars().shown.borrow().get(path.item() as usize)
            {
                card.show(entry, self.picture(&entry.video).as_deref());
                if let Some(views) = card.ivars().get() {
                    // SAFETY: `self` implements the action, and lives as long as the app.
                    unsafe { views.trash.setTarget(Some(self)) };
                }
            }
            item
        }
    }

    unsafe impl NSCollectionViewDelegate for Home {}

    unsafe impl NSMenuDelegate for Home {
        // A right click selects its card, so that the menu is about what the user sees. Later, the
        // pointer is somewhere on the menu.
        #[unsafe(method(menuWillOpen:))]
        fn menu_will_open(&self, _: &NSMenu) {
            self.select_under_pointer();
        }
    }

    impl Home {
        #[unsafe(method(chooseFilter:))]
        fn choose_filter(&self, button: &NSButton) {
            self.ivars().filter.set(button.tag() as usize);
            self.filter();
        }

        #[unsafe(method(chooseOrder:))]
        fn choose_order(&self, _: Option<&AnyObject>) {
            self.filter();
        }

        /// Opens the editor. A click with Command or Shift only selects, for several at once.
        #[unsafe(method(clickCard:))]
        fn click_card(&self, click: &NSClickGestureRecognizer) {
            let held = NSEventModifierFlags::Command | NSEventModifierFlags::Shift;
            if click.modifierFlags().intersects(held) {
                return;
            }
            if let Some(entry) = self.clicked(click) {
                crate::app::on_main(move |app| app.edit(&entry.video));
            }
        }

        #[unsafe(method(openCard:))]
        fn open_card(&self, _: Option<&AnyObject>) {
            if let Some(entry) = self.selected().into_iter().next() {
                crate::app::on_main(move |app| app.edit(&entry.video));
            }
        }

        #[unsafe(method(playRecording:))]
        fn play(&self, _: Option<&AnyObject>) {
            self.open_chosen();
        }

        #[unsafe(method(revealRecording:))]
        fn reveal(&self, _: Option<&AnyObject>) {
            let urls = self.chosen_urls();
            if !urls.is_empty() {
                let urls = NSArray::from_retained_slice(&urls);
                NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
            }
        }

        #[unsafe(method(renameRecording:))]
        fn rename(&self, _: Option<&AnyObject>) {
            if let Some(entry) = self.selected().into_iter().next() {
                self.ask_name(&entry);
            }
        }

        /// Deletes the card of a button, or the selected ones for a menu item.
        #[unsafe(method(trashRecording:))]
        fn trash(&self, sender: Option<&AnyObject>) {
            let button = sender.and_then(|sender| sender.downcast_ref::<NSButton>());
            let entries = match button {
                Some(button) => self.entry_of(button).into_iter().collect(),
                None => self.selected(),
            };
            self.ask_trash(&entries);
        }

        #[unsafe(method(importVideo:))]
        fn import(&self, _: Option<&AnyObject>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            panel.setAllowsMultipleSelection(true);
            let message = t("Choose videos to copy into your library.");
            panel.setMessage(Some(&NSString::from_str(message)));
            panel.setPrompt(Some(&NSString::from_str(t("Import"))));
            if panel.runModal() != NSModalResponseOK {
                return;
            }
            let files: Vec<_> = panel.URLs().iter().filter_map(|url| url.to_file_path()).collect();
            let result = files.iter().try_for_each(|file| library::import(file));
            self.reload();
            if let Err(error) = result {
                self.alert(t("The video was not imported."), &error.to_string());
            }
        }
    }
);

/// The picture of a card. Making one takes a frame of the video, which can be in 4K, so a small copy
/// is kept.
fn small_picture(video: &Path) -> Option<CFRetained<CGImage>> {
    let file = library::picture_file(video).ok();
    let kept = file.as_ref().filter(|file| file.exists());
    if let Some(picture) = kept.and_then(|file| samples::picture(file, PICTURE_SIZE as i32)) {
        return Some(picture);
    }
    let picture = media::thumbnail(video, PICTURE_SIZE)?;
    if let Some(file) = file {
        // Without a copy, it is made again the next time.
        let _ = samples::save(&picture, &file);
    }
    Some(picture)
}

/// Lets the next change of what is in `view` fade in.
pub fn fade(view: &NSView) {
    let is_calm = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    if let Some(layer) = view.layer().filter(|_| !is_calm) {
        let fade = CATransition::new();
        fade.setDuration(FADE);
        layer.addAnimation_forKey(&fade, None);
    }
}

/// The same for everything in `window`.
fn fade_window(window: &NSWindow) {
    // SAFETY: a plain property read. The window keeps the frame around its content.
    let frame = window
        .contentView()
        .and_then(|content| unsafe { content.superview() });
    if let Some(frame) = frame {
        fade(&frame);
    }
}

pub fn megabytes(bytes: u64) -> String {
    match bytes {
        ..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

/// A picture on its way to the main thread.
pub struct Made(pub CFRetained<CGImage>);

// SAFETY: a CGImage never changes.
unsafe impl Send for Made {}

impl Home {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            all: RefCell::default(),
            shown: RefCell::default(),
            filter: Cell::default(),
            pictures: RefCell::default(),
            queue: DispatchQueue::new("Frame Recorder thumbnails", DispatchQueueAttr::SERIAL),
            settings: Settings::new(mtm),
            is_in_settings: Cell::default(),
            scrolled: Cell::default(),
            views: RefCell::default(),
        });
        // SAFETY: `init` of NSObject.
        unsafe { msg_send![super(this), init] }
    }

    /// Opens the window with the recordings. The app then also is in the Dock, like any other with a
    /// window.
    pub fn show(&self) {
        self.open(false);
    }

    /// The same with the settings.
    pub fn show_settings(&self) {
        self.open(true);
    }

    pub fn settings(&self) -> &Settings {
        &self.ivars().settings
    }

    fn views(&self) -> Option<Rc<Views>> {
        self.ivars().views.borrow().clone()
    }

    fn open(&self, is_in_settings: bool) {
        let ivars = self.ivars();
        let views = self.views().unwrap_or_else(|| self.build(None));
        let was_visible = self.is_visible();
        if ivars.is_in_settings.replace(is_in_settings) != is_in_settings && was_visible {
            fade(&views.content);
        }
        self.show_page(&views);
        self.reload();
        if !was_visible {
            let all = ivars.all.borrow();
            let videos: Vec<_> = all.iter().map(|entry| entry.video.clone()).collect();
            ivars.queue.exec_async(move || {
                // What is left over only takes some space.
                let _ = library::remove_other_pictures(&videos);
            });
        }
        crate::app::with(|app| app.update_dock(true));
        self.bring_to_front();
    }

    /// Also needed when the app leaves the Dock, because macOS then turns to another app.
    pub fn bring_to_front(&self) {
        if let Some(views) = self.views() {
            views.window.makeKeyAndOrderFront(None);
            // The user may just have stopped a recording of another app, which is still in front.
            // macOS would leave it there if it is only asked politely.
            views.window.orderFrontRegardless();
            #[expect(
                deprecated,
                reason = "the replacement leaves the app that is in front there"
            )]
            NSApplication::sharedApplication(self.mtm()).activateIgnoringOtherApps(true);
        }
    }

    /// Shows the editor in the window, in place of the library.
    pub fn show_editor(&self, studio: &Studio) {
        let views = self.views().unwrap_or_else(|| self.build(None));
        if self.is_visible() {
            let scrolled = views.grid.visibleRect().origin;
            self.ivars().scrolled.set(Some(scrolled));
            fade_window(&views.window);
        }
        self.clear();
        self.ivars().is_in_settings.set(false);
        studio.launch(&views.window);
    }

    /// Puts the library back into the window.
    pub fn hide_editor(&self) {
        let Some(views) = self.views() else {
            return;
        };
        if self.is_visible() {
            fade_window(&views.window);
        }
        views
            .window
            .setDelegate(Some(ProtocolObject::from_ref(self)));
        views.window.setContentView(Some(&views.whole));
        views.window.setContentMinSize(MIN_SIZE);
        self.show_page(&views);
        self.refresh();
        if let Some(scrolled) = self.ivars().scrolled.take() {
            // The cards only have their places after a layout.
            views.window.layoutIfNeeded();
            views.grid.scrollPoint(scrolled);
        }
    }

    /// Whether the window shows the library or the settings, and not the editor.
    fn is_shown(&self) -> bool {
        self.views().is_some_and(|views| {
            let content = views.window.contentView();
            views.window.isVisible() && content.is_some_and(|content| content == views.whole)
        })
    }

    /// Forgets everything that can be read again. The pictures take the most memory.
    fn clear(&self) {
        self.ivars().pictures.borrow_mut().clear();
        self.ivars().shown.borrow_mut().clear();
        self.ivars().settings.close();
        if let Some(views) = self.views() {
            views.grid.reloadData();
        }
    }

    /// Shows either the recordings or the settings.
    fn show_page(&self, views: &Views) {
        let ivars = self.ivars();
        let is_in_settings = ivars.is_in_settings.get();
        views.recordings.setHidden(is_in_settings);
        ivars.settings.view().setHidden(!is_in_settings);
        views
            .rail
            .choose(Some(if is_in_settings { SETTINGS } else { HOME }));
        let title = if is_in_settings {
            t("Settings")
        } else {
            t("Library")
        };
        views.window.setTitle(&NSString::from_str(title));
        if is_in_settings {
            ivars.settings.fill();
            views.window.makeFirstResponder(Some(ivars.settings.view()));
        } else {
            ivars.settings.clear();
        }
    }

    /// Builds what is in the window again, in the language that is set now.
    pub fn rebuild(&self) {
        let Some(old) = self.views() else {
            return;
        };
        self.ivars().settings.clear();
        let views = self.build(Some(old.window.clone()));
        if self.is_visible() {
            self.show_page(&views);
            self.reload();
        }
    }

    pub fn is_visible(&self) -> bool {
        let views = self.views();
        views.is_some_and(|views| views.window.isVisible())
    }

    pub fn close(&self) {
        if let Some(views) = self.views() {
            views.window.close();
        }
    }

    /// Shows a change on disk, if the library is open.
    pub fn refresh(&self) {
        if self.is_shown() {
            self.reload();
        }
    }

    fn reload(&self) {
        let Some(views) = self.views() else {
            return;
        };
        let (all, title, text) = match library::list() {
            Ok(all) => (
                all,
                t("No recordings yet"),
                t("Record your first video, or import one.").into(),
            ),
            Err(error) => (
                Vec::new(),
                t("The recordings cannot be shown"),
                sentence(&error.to_string()),
            ),
        };
        views.empty_title.setStringValue(&NSString::from_str(title));
        views.empty_text.setStringValue(&NSString::from_str(&text));
        *self.ivars().all.borrow_mut() = all;
        self.filter();
    }

    /// Applies the search, the filter and the order.
    fn filter(&self) {
        let ivars = self.ivars();
        let Some(views) = self.views() else {
            return;
        };
        let search = views.search.stringValue().to_string().to_lowercase();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let since = FILTERS[ivars.filter.get()]
            .1
            .map_or(0, |age| now.saturating_sub(age));
        let all = ivars.all.borrow();
        let is_match =
            |entry: &&Entry| entry.created >= since && entry.name.to_lowercase().contains(&search);
        let mut shown: Vec<Entry> = all.iter().filter(is_match).cloned().collect();
        // Newest first is how they come.
        match views.order.indexOfSelectedItem() {
            1 => shown.reverse(),
            2 => shown.sort_by_key(|entry| entry.name.to_lowercase()),
            3 => shown.sort_by_key(|entry| std::cmp::Reverse(entry.length)),
            4 => shown.sort_by_key(|entry| std::cmp::Reverse(entry.size)),
            _ => {}
        }
        for button in &views.filters {
            let is_chosen = button.tag() as usize == ivars.filter.get();
            let color = if is_chosen {
                grey(0.2)
            } else {
                NSColor::clearColor()
            };
            color_view(button, &color, 6.0);
            button.setContentTintColor(Some(&grey(if is_chosen { 1.0 } else { 0.6 })));
        }
        let count = match all.len() {
            1 => t("1 recording").into(),
            count => fill(t("{} recordings"), &[&count.to_string()]),
        };
        views.count.setStringValue(&NSString::from_str(&count));
        if !all.is_empty() && shown.is_empty() {
            views
                .empty_title
                .setStringValue(&NSString::from_str(t("Nothing found")));
            let text = t("Try another search or filter.");
            views.empty_text.setStringValue(&NSString::from_str(text));
        }
        views.empty.setHidden(!shown.is_empty());

        // The same recordings stay selected.
        let selected: Vec<_> = self
            .selected()
            .into_iter()
            .map(|entry| entry.video)
            .collect();
        let paths = shown
            .iter()
            .enumerate()
            .filter(|(_, entry)| selected.contains(&entry.video));
        let paths: Vec<_> = paths
            .map(|(i, _)| NSIndexPath::indexPathForItem_inSection(i as NSInteger, 0))
            .collect();
        *ivars.shown.borrow_mut() = shown;
        views.grid.reloadData();
        views
            .grid
            .setSelectionIndexPaths(&NSSet::from_retained_slice(&paths));
    }

    /// The picture of a recording. The first time, it is made and shown later.
    fn picture(&self, video: &Path) -> Option<Retained<NSImage>> {
        let mut pictures = self.ivars().pictures.borrow_mut();
        if let Some(picture) = pictures.get(video) {
            return picture.clone();
        }
        pictures.insert(video.into(), None);
        let video = video.to_owned();
        self.ivars().queue.exec_async(move || {
            let made = autoreleasepool(|_| small_picture(&video)).map(Made);
            crate::app::on_main(move |app| {
                if let Some(Made(image)) = made {
                    app.home().show_picture(&video, &image);
                }
            });
        });
        None
    }

    fn show_picture(&self, video: &Path, image: &CGImage) {
        let image = NSImage::initWithCGImage_size(NSImage::alloc(), image, NSSize::ZERO);
        let shown = self.ivars().shown.borrow();
        let index = shown.iter().position(|entry| entry.video == video);
        // The window was closed, or the recording is gone.
        let (Some(index), Some(views)) = (index, self.views()) else {
            return;
        };
        self.ivars()
            .pictures
            .borrow_mut()
            .insert(video.into(), Some(image.clone()));
        let path = NSIndexPath::indexPathForItem_inSection(index as NSInteger, 0);
        let item = views.grid.itemAtIndexPath(&path);
        if let Some(card) = item.as_ref().and_then(|item| item.downcast_ref::<Card>()) {
            card.show(&shown[index], Some(&image));
        }
    }

    fn selected(&self) -> Vec<Entry> {
        let Some(views) = self.views() else {
            return Vec::new();
        };
        let shown = self.ivars().shown.borrow();
        let paths = views.grid.selectionIndexPaths();
        let entries = paths
            .iter()
            .filter_map(|path| shown.get(path.item() as usize).cloned());
        entries.collect()
    }

    fn select_under_pointer(&self) {
        let Some(views) = self.views() else {
            return;
        };
        let point = views.window.mouseLocationOutsideOfEventStream();
        let path = views
            .grid
            .indexPathForItemAtPoint(views.grid.convertPoint_fromView(point, None));
        let selected = views.grid.selectionIndexPaths();
        if path
            .as_ref()
            .is_some_and(|path| selected.containsObject(path))
        {
            return;
        }
        let paths: Vec<_> = path.into_iter().collect();
        views
            .grid
            .setSelectionIndexPaths(&NSSet::from_retained_slice(&paths));
    }

    /// The recording that was clicked on, unless it was on its trash button.
    fn clicked(&self, click: &NSClickGestureRecognizer) -> Option<Entry> {
        let views = self.views()?;
        let grid = &views.grid;
        let path = grid.indexPathForItemAtPoint(click.locationInView(Some(grid)))?;
        let item = grid.itemAtIndexPath(&path)?;
        let trash = &item.downcast_ref::<Card>()?.ivars().get()?.trash;
        let place = click.locationInView(Some(trash));
        if trash.mouse_inRect(place, trash.bounds()) {
            return None;
        }
        let shown = self.ivars().shown.borrow();
        shown.get(path.item() as usize).cloned()
    }

    /// The recording of the card that `button` is on.
    fn entry_of(&self, button: &NSButton) -> Option<Entry> {
        let views = self.views()?;
        let grid = &views.grid;
        let place = grid.convertPoint_fromView(button.bounds().mid(), Some(button));
        let path = grid.indexPathForItemAtPoint(place)?;
        let shown = self.ivars().shown.borrow();
        shown.get(path.item() as usize).cloned()
    }

    fn ask_trash(&self, entries: &[Entry]) {
        if entries.is_empty() {
            return;
        }
        let alert = NSAlert::new(self.mtm());
        let title = match entries {
            [entry] => fill(t("Move “{}” to the Trash?"), &[&entry.name]),
            _ => fill(
                t("Move {} recordings to the Trash?"),
                &[&entries.len().to_string()],
            ),
        };
        alert.setMessageText(&NSString::from_str(&title));
        let text = t("Until you empty the Trash, you can take it out again.");
        alert.setInformativeText(&NSString::from_str(text));
        alert.addButtonWithTitle(&NSString::from_str(t("Move to Trash")));
        alert.addButtonWithTitle(&NSString::from_str(t("Cancel")));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return;
        }
        let result = entries
            .iter()
            .try_for_each(|entry| library::trash(&entry.video));
        self.reload();
        if let Err(error) = result {
            self.alert(t("The recording was not deleted."), &error.to_string());
        }
    }

    fn open_chosen(&self) {
        for url in self.chosen_urls() {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }

    fn chosen_urls(&self) -> Vec<Retained<NSURL>> {
        let chosen = self.selected();
        chosen
            .iter()
            .filter_map(|entry| NSURL::from_file_path(&entry.video))
            .collect()
    }

    fn ask_name(&self, entry: &Entry) {
        let mtm = self.mtm();
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(t("Rename recording")));
        alert.addButtonWithTitle(&NSString::from_str(t("Rename")));
        alert.addButtonWithTitle(&NSString::from_str(t("Cancel")));
        let area = NSRect::new(NSPoint::ZERO, NSSize::new(280.0, 24.0));
        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), area);
        field.setStringValue(&NSString::from_str(&entry.name));
        alert.setAccessoryView(Some(&field));
        alert.window().setInitialFirstResponder(Some(&field));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return;
        }
        let result = library::rename(&entry.video, &field.stringValue().to_string());
        self.reload();
        if let Err(error) = result {
            self.alert(t("The recording was not renamed."), &error.to_string());
        }
    }

    fn alert(&self, title: &str, reason: &str) {
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(&sentence(reason)));
        alert.runModal();
    }

    /// A flat button. Without a target, its action goes to the app.
    fn button(
        &self,
        title: &str,
        icon: &str,
        action: Sel,
        is_own: bool,
        color: &NSColor,
    ) -> Retained<NSButton> {
        let target: Option<&AnyObject> = if is_own { Some(self) } else { None };
        // SAFETY: `self` and the app implement the actions they get, and live as long as the app.
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(title),
                target,
                Some(action),
                self.mtm(),
            )
        };
        button.setBordered(false);
        if !icon.is_empty() {
            button.setImage(Some(&spaced(&symbol(icon, ""))));
            button.setImagePosition(NSCellImagePosition::ImageLeading);
            button.setImageHugsTitle(true);
        }
        // SAFETY: a constant.
        let weight = unsafe { NSFontWeightMedium };
        button.setFont(Some(&NSFont::systemFontOfSize_weight(13.0, weight)));
        button.setContentTintColor(Some(&grey(1.0)));
        color_view(&button, color, 8.0);
        let width = button.fittingSize().width + 26.0;
        button
            .widthAnchor()
            .constraintGreaterThanOrEqualToConstant(width)
            .setActive(true);
        button
            .heightAnchor()
            .constraintEqualToConstant(34.0)
            .setActive(true);
        button
    }

    fn stack(&self, views: &[&NSView], is_row: bool, spacing: f64) -> Retained<NSStackView> {
        let stack = NSStackView::stackViewWithViews(&NSArray::from_slice(views), self.mtm());
        stack.setOrientation(if is_row {
            NSUserInterfaceLayoutOrientation::Horizontal
        } else {
            NSUserInterfaceLayoutOrientation::Vertical
        });
        if !is_row {
            stack.setAlignment(NSLayoutAttribute::Leading);
        }
        stack.setSpacing(spacing);
        stack
    }

    /// Takes up all the space that the other views in a stack leave.
    fn spacer(&self) -> Retained<NSView> {
        let view = NSView::initWithFrame(NSView::alloc(self.mtm()), NSRect::ZERO);
        for direction in [
            NSLayoutConstraintOrientation::Horizontal,
            NSLayoutConstraintOrientation::Vertical,
        ] {
            view.setContentHuggingPriority_forOrientation(1.0, direction);
        }
        view
    }

    fn build_sidebar(&self) -> (Retained<NSStackView>, Retained<Rail>) {
        let record = self.button(
            t("Record new"),
            "record.circle",
            sel!(newRecording:),
            false,
            &accent(),
        );
        record.setContentTintColor(Some(&white()));
        let clear = NSColor::clearColor();
        let pages = [
            (t("Home"), "house.fill", sel!(showRecordings:)),
            (t("Open folder"), "folder", sel!(openFolder:)),
            (t("Settings"), "gearshape.fill", sel!(showSettings:)),
        ];
        let pages = pages.map(|(name, icon, action)| {
            let button = self.button(name, icon, action, false, &clear);
            button.setAlignment(NSTextAlignment::Left);
            button
        });
        for button in pages.iter().chain([&record]) {
            button
                .widthAnchor()
                .constraintEqualToConstant(SIDEBAR - 2.0 * MARGIN)
                .setActive(true);
        }
        let rail = Rail::new(pages.into(), SETTINGS, &self.spacer(), self.mtm());
        (self.stack(&[&record, &rail], false, 18.0), rail)
    }

    fn build_grid(&self) -> Retained<NSCollectionView> {
        let mtm = self.mtm();
        let layout = NSCollectionViewFlowLayout::new(mtm);
        layout.setItemSize(CARD);
        layout.setMinimumInteritemSpacing(16.0);
        layout.setMinimumLineSpacing(16.0);
        layout.setSectionInset(NSEdgeInsets {
            top: 4.0,
            left: PADDING,
            bottom: PADDING,
            right: PADDING,
        });
        let grid = NSCollectionView::initWithFrame(NSCollectionView::alloc(mtm), NSRect::ZERO);
        grid.setCollectionViewLayout(Some(&layout));
        grid.setSelectable(true);
        grid.setAllowsMultipleSelection(true);
        grid.setAllowsEmptySelection(true);
        grid.setBackgroundColors(Some(&NSArray::from_retained_slice(
            &[NSColor::clearColor()],
        )));
        // SAFETY: `Card` is a collection view item, and `self` lives as long as the app.
        unsafe {
            grid.registerClass_forItemWithIdentifier(
                Some(Card::class()),
                &NSString::from_str(CARD_ID),
            );
            let click = NSClickGestureRecognizer::initWithTarget_action(
                NSClickGestureRecognizer::alloc(mtm),
                Some(self),
                Some(sel!(clickCard:)),
            );
            // The card is still selected right away.
            click.setDelaysPrimaryMouseButtonEvents(false);
            grid.addGestureRecognizer(&click);
        }
        grid.setDataSource(Some(ProtocolObject::from_ref(self)));
        grid.setDelegate(Some(ProtocolObject::from_ref(self)));

        let menu = NSMenu::new(mtm);
        for (title, action) in [
            (t("Edit"), sel!(openCard:)),
            (t("Play"), sel!(playRecording:)),
            (t("Rename…"), sel!(renameRecording:)),
            (t("Show in Finder"), sel!(revealRecording:)),
            (t("Move to Trash"), sel!(trashRecording:)),
        ] {
            // SAFETY: `self` implements all of these.
            unsafe {
                let title = NSString::from_str(title);
                let item = menu.addItemWithTitle_action_keyEquivalent(
                    &title,
                    Some(action),
                    ns_string!(""),
                );
                item.setTarget(Some(self));
            }
        }
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        // SAFETY: a menu for a view.
        unsafe { grid.setMenu(Some(&menu)) };
        grid
    }

    /// Fills `window`, or a new one.
    fn build(&self, window: Option<Retained<NSWindow>>) -> Rc<Views> {
        let mtm = self.mtm();
        let title = label(t("Your recordings"), 18.0, true, 1.0, mtm);
        let count = label("", 13.0, false, 0.6, mtm);
        let search = NSSearchField::initWithFrame(NSSearchField::alloc(mtm), NSRect::ZERO);
        search.setPlaceholderString(Some(&NSString::from_str(t("Search recordings…"))));
        search.setControlSize(NSControlSize::Large);
        // SAFETY: `self` lives as long as the app.
        unsafe { search.setDelegate(Some(ProtocolObject::from_ref(self))) };
        search.setContentHuggingPriority_forOrientation(
            1.0,
            NSLayoutConstraintOrientation::Horizontal,
        );
        let import = self.button(
            t("Import"),
            "square.and.arrow.down",
            sel!(importVideo:),
            true,
            &grey(0.18),
        );

        let filters: Vec<_> = FILTERS
            .iter()
            .enumerate()
            .map(|(i, (name, _))| {
                let clear = NSColor::clearColor();
                let button = self.button(t(name), "", sel!(chooseFilter:), true, &clear);
                button.setTag(i as NSInteger);
                button
            })
            .collect();
        let order =
            NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), NSRect::ZERO, false);
        order.setBordered(false);
        for name in ORDERS {
            order.addItemWithTitle(&NSString::from_str(t(name)));
        }
        // SAFETY: `self` implements the action, and lives as long as the app.
        unsafe {
            order.setTarget(Some(self));
            order.setAction(Some(sel!(chooseOrder:)));
        }

        let titles = self.stack(&[&title, &count], true, 10.0);
        titles.setAlignment(NSLayoutAttribute::FirstBaseline);
        let first = self.stack(&[&search, &import], true, 12.0);
        let space = self.spacer();
        let mut row: Vec<&NSView> = filters.iter().map(|button| -> &NSView { button }).collect();
        row.extend([&*space, &**order]);
        let second = self.stack(&row, true, 4.0);
        let head = self.stack(&[&titles, &first, &second], false, 16.0);
        for row in [&first, &second] {
            row.widthAnchor()
                .constraintEqualToAnchor(&head.widthAnchor())
                .setActive(true);
        }

        let grid = self.build_grid();
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::ZERO);
        scroll.setDocumentView(Some(&grid));
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let empty_title = label("", 15.0, true, 1.0, mtm);
        let empty_text = label("", 13.0, false, 0.6, mtm);
        let empty_icon = NSImageView::imageViewWithImage(&symbol("photo.on.rectangle", ""), mtm);
        empty_icon.setContentTintColor(Some(&grey(0.4)));
        let empty = self.stack(&[&empty_icon, &empty_title, &empty_text], false, 10.0);
        empty.setAlignment(NSLayoutAttribute::CenterX);

        let recordings = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        for view in [&*head as &NSView, &scroll, &empty] {
            view.setTranslatesAutoresizingMaskIntoConstraints(false);
            recordings.addSubview(view);
        }
        let content = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        color_view(&content, &grey(0.1), 16.0);
        pin(&recordings, &content, [0.0; 4]);
        pin(self.ivars().settings.view(), &content, [0.0; 4]);

        let whole = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::ZERO, SIZE));
        color_view(&whole, &grey(0.03), 0.0);
        // The buttons that close and resize the window are above the sidebar.
        let (sidebar, rail) = self.build_sidebar();
        pin(&content, &whole, [MARGIN, SIDEBAR, MARGIN, MARGIN]);
        sidebar.setTranslatesAutoresizingMaskIntoConstraints(false);
        whole.addSubview(&sidebar);
        let constraints = [
            sidebar
                .topAnchor()
                .constraintEqualToAnchor_constant(&whole.topAnchor(), 46.0),
            sidebar
                .leadingAnchor()
                .constraintEqualToAnchor_constant(&whole.leadingAnchor(), MARGIN),
            sidebar
                .bottomAnchor()
                .constraintEqualToAnchor_constant(&whole.bottomAnchor(), -MARGIN),
            head.topAnchor()
                .constraintEqualToAnchor_constant(&recordings.topAnchor(), PADDING),
            head.leadingAnchor()
                .constraintEqualToAnchor_constant(&recordings.leadingAnchor(), PADDING),
            head.trailingAnchor()
                .constraintEqualToAnchor_constant(&recordings.trailingAnchor(), -PADDING),
            scroll
                .topAnchor()
                .constraintEqualToAnchor_constant(&head.bottomAnchor(), 14.0),
            scroll
                .leadingAnchor()
                .constraintEqualToAnchor(&recordings.leadingAnchor()),
            scroll
                .trailingAnchor()
                .constraintEqualToAnchor(&recordings.trailingAnchor()),
            scroll
                .bottomAnchor()
                .constraintEqualToAnchor(&recordings.bottomAnchor()),
            empty
                .centerXAnchor()
                .constraintEqualToAnchor(&scroll.centerXAnchor()),
            empty
                .centerYAnchor()
                .constraintEqualToAnchor(&scroll.centerYAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints));

        let window = if let Some(window) = window {
            window.setContentView(Some(&whole));
            window
        } else {
            let window = plain_window(t("Library"), &whole, SIZE, MIN_SIZE, mtm);
            window.setDelegate(Some(ProtocolObject::from_ref(self)));
            window
        };
        let views = Rc::new(Views {
            window,
            whole,
            rail,
            content,
            recordings,
            grid,
            count,
            search,
            order,
            filters,
            empty,
            empty_title,
            empty_text,
        });
        self.ivars().views.replace(Some(views.clone()));
        views
    }
}
