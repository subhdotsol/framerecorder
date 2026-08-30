//! The window that lists the recordings: play, rename, show in Finder, move to the Trash.

use std::cell::{Cell, OnceCell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::{
    NSArray, NSEdgeInsets, NSIndexSet, NSInteger, NSNotification, NSObject, NSPoint, NSRect,
    NSSize, NSString, NSURL, ns_string,
};

use crate::controller::sentence;
use crate::library::{self, Entry};
use crate::panel::clock;

const SIZE: NSSize = NSSize::new(680.0, 380.0);
const MARGIN: f64 = 12.0;
/// ID, title and width of each column.
const COLUMNS: [(&str, &str, f64); 4] = [
    ("name", "Name", 270.0),
    ("created", "Date", 150.0),
    ("length", "Length", 70.0),
    ("size", "Size", 80.0),
];

pub struct Ivars {
    entries: RefCell<Vec<Entry>>,
    /// A name is being edited. The list stays as it is until that ends.
    is_renaming: Cell<bool>,
    views: OnceCell<Views>,
}

struct Views {
    window: Retained<NSWindow>,
    table: Retained<NSTableView>,
    /// Says that there is nothing yet, or what went wrong.
    message: Retained<NSTextField>,
    buttons: Vec<Retained<NSButton>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FrameRecorderRecordings"]
    #[ivars = Ivars]
    pub struct Recordings;

    unsafe impl NSObjectProtocol for Recordings {}

    unsafe impl NSWindowDelegate for Recordings {
        // Files may have changed in the meantime.
        #[unsafe(method(windowDidBecomeKey:))]
        fn did_become_key(&self, _: &NSNotification) {
            self.reload();
        }
    }

    unsafe impl NSControlTextEditingDelegate for Recordings {
        // After Return, and after a click somewhere else.
        #[unsafe(method(controlTextDidEndEditing:))]
        fn did_end_editing(&self, notification: &NSNotification) {
            let field = notification.object();
            if let Some(field) = field.and_then(|field| field.downcast::<NSTextField>().ok()) {
                self.finish_rename(&field);
            }
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, control: &NSControl, _: &NSTextView, command: Sel) -> bool {
            let is_escape = command == sel!(cancelOperation:);
            if is_escape {
                control.abortEditing();
                self.ivars().is_renaming.set(false);
                self.reload();
            }
            is_escape
        }
    }

    unsafe impl NSTextFieldDelegate for Recordings {}

    unsafe impl NSTableViewDataSource for Recordings {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _: &NSTableView) -> NSInteger {
            self.ivars().entries.borrow().len() as NSInteger
        }
    }

    unsafe impl NSTableViewDelegate for Recordings {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view(
            &self,
            _: &NSTableView,
            column: Option<&NSTableColumn>,
            row: NSInteger,
        ) -> Option<Retained<NSView>> {
            self.cell_at(column, row)
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_did_change(&self, _: &NSNotification) {
            self.update_buttons();
        }
    }

    impl Recordings {
        #[unsafe(method(playRecording:))]
        fn play(&self, _: Option<&AnyObject>) {
            for url in self.chosen_urls() {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }

        #[unsafe(method(revealRecording:))]
        fn reveal(&self, _: Option<&AnyObject>) {
            let urls = self.chosen_urls();
            if !urls.is_empty() {
                let urls = NSArray::from_retained_slice(&urls);
                NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
            }
        }

        /// Turns the name into a text field.
        #[unsafe(method(renameRecording:))]
        fn rename(&self, _: Option<&AnyObject>) {
            let Some(row) = self.chosen().first().copied() else {
                return;
            };
            let Some(views) = self.ivars().views.get() else {
                return;
            };
            let cell = views.table.viewAtColumn_row_makeIfNecessary(0, row as NSInteger, true);
            let field = cell.and_then(|cell| cell.subviews().firstObject());
            if let Some(field) = field.and_then(|field| field.downcast::<NSTextField>().ok()) {
                self.ivars().is_renaming.set(true);
                field.setEditable(true);
                views.window.makeFirstResponder(Some(&field));
            }
        }

        #[unsafe(method(trashRecording:))]
        fn trash(&self, _: Option<&AnyObject>) {
            let entries = self.ivars().entries.borrow().clone();
            let chosen = self.chosen();
            let mut chosen = chosen.iter().filter_map(|row| entries.get(*row));
            let result = chosen.try_for_each(|entry| library::trash(&entry.video));
            self.reload();
            if let Err(error) = result {
                self.alert("The recording was not deleted.", &error.to_string());
            }
        }
    }
);

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

impl Recordings {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            entries: RefCell::default(),
            is_renaming: Cell::default(),
            views: OnceCell::new(),
        });
        // SAFETY: `init` of NSObject.
        unsafe { msg_send![super(this), init] }
    }

    /// Opens the window in front of everything.
    pub fn show(&self) {
        let views = self.ivars().views.get_or_init(|| self.build());
        self.reload();
        NSApplication::sharedApplication(self.mtm()).activate();
        views.window.makeKeyAndOrderFront(None);
    }

    /// Shows a change on disk, if the window is open.
    pub fn refresh(&self) {
        let views = self.ivars().views.get();
        if views.is_some_and(|views| views.window.isVisible()) {
            self.reload();
        }
    }

    fn reload(&self) {
        let Some(views) = self.ivars().views.get() else {
            return;
        };
        if self.ivars().is_renaming.get() {
            return;
        }
        let selected: Vec<_> = {
            let entries = self.ivars().entries.borrow();
            let selected = self.selected();
            let selected = selected.iter().filter_map(|row| entries.get(*row));
            selected.map(|entry| entry.video.clone()).collect()
        };
        let (entries, message) = match library::list() {
            Ok(entries) if entries.is_empty() => (entries, "No recordings yet.".into()),
            Ok(entries) => (entries, String::new()),
            Err(error) => (Vec::new(), sentence(&error.to_string())),
        };
        views.message.setStringValue(&NSString::from_str(&message));
        views.message.setHidden(message.is_empty());
        let is_selected = |entry: &Entry| selected.contains(&entry.video);
        let rows: Vec<_> = (0..entries.len())
            .filter(|row| is_selected(&entries[*row]))
            .collect();
        *self.ivars().entries.borrow_mut() = entries;
        views.table.reloadData();
        for (i, row) in rows.into_iter().enumerate() {
            let row = NSIndexSet::indexSetWithIndex(row);
            views
                .table
                .selectRowIndexes_byExtendingSelection(&row, i > 0);
        }
        self.update_buttons();
    }

    fn finish_rename(&self, field: &NSTextField) {
        let Some(views) = self.ivars().views.get() else {
            return;
        };
        self.ivars().is_renaming.set(false);
        let row = usize::try_from(views.table.rowForView(field)).ok();
        let entry = row.and_then(|row| self.ivars().entries.borrow().get(row).cloned());
        let Some(entry) = entry else {
            return;
        };
        let result = library::rename(&entry.video, &field.stringValue().to_string());
        self.reload();
        if let Err(error) = result {
            self.alert("The recording was not renamed.", &error.to_string());
        }
    }

    fn selected(&self) -> Vec<usize> {
        let Some(views) = self.ivars().views.get() else {
            return Vec::new();
        };
        let count = self.ivars().entries.borrow().len();
        let is_selected = |row: &usize| views.table.isRowSelected(*row as NSInteger);
        (0..count).filter(is_selected).collect()
    }

    /// The rows that an action is about: the one that was right-clicked, or the selected ones.
    fn chosen(&self) -> Vec<usize> {
        let selected = self.selected();
        let clicked = self.ivars().views.get().map(|v| v.table.clickedRow());
        match clicked.and_then(|row| usize::try_from(row).ok()) {
            Some(row) if !selected.contains(&row) => vec![row],
            _ => selected,
        }
    }

    fn chosen_urls(&self) -> Vec<Retained<NSURL>> {
        let entries = self.ivars().entries.borrow();
        let chosen = self.chosen();
        let chosen = chosen.iter().filter_map(|row| entries.get(*row));
        chosen
            .filter_map(|entry| NSURL::from_file_path(&entry.video))
            .collect()
    }

    fn update_buttons(&self) {
        if let Some(views) = self.ivars().views.get() {
            let has_selection = !self.selected().is_empty();
            for button in &views.buttons {
                button.setEnabled(has_selection);
            }
        }
    }

    fn alert(&self, title: &str, reason: &str) {
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(&sentence(reason)));
        alert.runModal();
    }

    fn cell_at(&self, column: Option<&NSTableColumn>, row: NSInteger) -> Option<Retained<NSView>> {
        let entries = self.ivars().entries.borrow();
        let entry = entries.get(usize::try_from(row).ok()?)?;
        let column = column?.identifier().to_string();
        let text = match column.as_str() {
            "name" => entry.name.clone(),
            "created" => entry.created.clone(),
            "length" => entry.length.map_or("–".into(), |l| clock(l.as_secs())),
            _ => megabytes(entry.size),
        };
        Some(self.cell(&text, column == "name"))
    }

    /// A line of text in a table cell, centered in its row.
    fn cell(&self, text: &str, is_name: bool) -> Retained<NSView> {
        let mtm = self.mtm();
        let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        if is_name {
            // SAFETY: `self` lives as long as the app.
            unsafe { label.setDelegate(Some(ProtocolObject::from_ref(self))) };
        } else {
            label.setTextColor(Some(&NSColor::secondaryLabelColor()));
        }
        let cell = NSView::initWithFrame(NSView::alloc(mtm), NSRect::ZERO);
        cell.addSubview(&label);
        label.setTranslatesAutoresizingMaskIntoConstraints(false);
        let constraints = [
            label
                .leadingAnchor()
                .constraintEqualToAnchor(&cell.leadingAnchor()),
            label
                .trailingAnchor()
                .constraintEqualToAnchor(&cell.trailingAnchor()),
            label
                .centerYAnchor()
                .constraintEqualToAnchor(&cell.centerYAnchor()),
        ];
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&constraints));
        cell
    }

    fn build(&self) -> Views {
        let mtm = self.mtm();
        let table = NSTableView::initWithFrame(NSTableView::alloc(mtm), NSRect::ZERO);
        for (id, title, width) in COLUMNS {
            let column = NSTableColumn::initWithIdentifier(
                NSTableColumn::alloc(mtm),
                &NSString::from_str(id),
            );
            column.setTitle(&NSString::from_str(title));
            column.setWidth(width);
            table.addTableColumn(&column);
        }
        table.setStyle(NSTableViewStyle::Inset);
        table.setRowHeight(28.0);
        table.setUsesAlternatingRowBackgroundColors(true);
        table.setAllowsMultipleSelection(true);
        // SAFETY: `self` implements what these need, and lives as long as the app.
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(self)));
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
            table.setTarget(Some(self));
            table.setDoubleAction(Some(sel!(playRecording:)));
        }

        let actions: [(&str, Sel); 4] = [
            ("Play", sel!(playRecording:)),
            ("Rename", sel!(renameRecording:)),
            ("Show in Finder", sel!(revealRecording:)),
            ("Move to Trash", sel!(trashRecording:)),
        ];
        let menu = NSMenu::new(mtm);
        let mut buttons = Vec::new();
        for (title, action) in actions {
            let title = NSString::from_str(title);
            // SAFETY: see above.
            unsafe {
                let item = menu.addItemWithTitle_action_keyEquivalent(
                    &title,
                    Some(action),
                    ns_string!(""),
                );
                item.setTarget(Some(self));
                buttons.push(NSButton::buttonWithTitle_target_action(
                    &title,
                    Some(self),
                    Some(action),
                    mtm,
                ));
            }
        }
        // SAFETY: a menu for a view.
        unsafe { table.setMenu(Some(&menu)) };

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), NSRect::ZERO);
        scroll.setDocumentView(Some(&table));
        scroll.setHasVerticalScroller(true);
        let views: Vec<&NSView> = buttons.iter().map(|button| -> &NSView { button }).collect();
        let bar = NSStackView::stackViewWithViews(&NSArray::from_slice(&views), mtm);
        let message = NSTextField::labelWithString(ns_string!(""), mtm);
        message.setTextColor(Some(&NSColor::secondaryLabelColor()));

        let content = NSStackView::stackViewWithViews(
            &NSArray::from_slice(&[&**scroll as &NSView, &message, &bar]),
            mtm,
        );
        content.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        content.setAlignment(NSLayoutAttribute::Leading);
        content.setSpacing(MARGIN);
        content.setEdgeInsets(NSEdgeInsets {
            top: MARGIN,
            left: MARGIN,
            bottom: MARGIN,
            right: MARGIN,
        });
        let width = scroll
            .widthAnchor()
            .constraintEqualToAnchor_constant(&content.widthAnchor(), -2.0 * MARGIN);
        width.setActive(true);

        // SAFETY: closing the window does not free it, which is set below.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::ZERO, SIZE),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Miniaturizable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(ns_string!("Recordings"));
        window.setContentView(Some(&content));
        window.setContentMinSize(NSSize::new(480.0, 220.0));
        window.setContentSize(SIZE);
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        // SAFETY: we own the window, so closing it must not free it.
        unsafe { window.setReleasedWhenClosed(false) };
        window.center();
        Views {
            window,
            table,
            message,
            buttons,
        }
    }
}
