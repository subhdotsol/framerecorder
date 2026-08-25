//! The panels of the editor: what can be set, and the controls for it.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use block2::RcBlock;
use editor::samples::Samples;
use editor::scene::*;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, Message, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, ns_string};

use crate::home::{grey, label};
use crate::library;
use crate::widgets::*;

pub const WIDTH: f64 = 272.0;
const MARGIN: f64 = 16.0;
const INNER: f64 = WIDTH - 2.0 * MARGIN;
const TILE: NSSize = NSSize::new(43.0, 32.0);

const GRADIENTS: [(Color, Color); 10] = [
    ([0.36, 0.42, 0.95], [0.87, 0.45, 0.76]),
    ([0.13, 0.32, 0.86], [0.29, 0.78, 0.93]),
    ([0.98, 0.55, 0.38], [0.93, 0.27, 0.48]),
    ([0.09, 0.62, 0.52], [0.55, 0.85, 0.45]),
    ([0.99, 0.79, 0.42], [0.96, 0.49, 0.37]),
    ([0.42, 0.18, 0.66], [0.13, 0.13, 0.42]),
    ([0.89, 0.91, 0.95], [0.70, 0.76, 0.86]),
    ([0.17, 0.19, 0.24], [0.05, 0.06, 0.09]),
    ([0.98, 0.80, 0.86], [0.72, 0.78, 0.99]),
    ([0.05, 0.45, 0.47], [0.02, 0.12, 0.25]),
];
const COLORS: [Color; 10] = [
    [1.0, 1.0, 1.0],
    [0.93, 0.94, 0.96],
    [0.55, 0.57, 0.62],
    [0.15, 0.15, 0.17],
    [0.0, 0.0, 0.0],
    [0.15, 0.39, 0.92],
    [0.08, 0.60, 0.42],
    [0.97, 0.75, 0.18],
    [0.92, 0.29, 0.24],
    [0.56, 0.27, 0.85],
];
const MARKS: [Color; 6] = [
    [0.23, 0.51, 0.96],
    [0.99, 0.83, 0.20],
    [0.96, 0.30, 0.30],
    [0.20, 0.80, 0.45],
    [0.70, 0.40, 0.98],
    [1.0, 1.0, 1.0],
];

/// A number or a switch, by the tag of its control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Padding,
    Blur,
    Shadow,
    Radius,
    ShowPointer,
    PointerSize,
    Smoothing,
    Sway,
    Press,
    ClickSize,
    AlwaysArrow,
    HideIdle,
    KeepSize,
    Halo,
    ShowFacecam,
    FacecamSize,
    Roundness,
    Softness,
    FacecamMargin,
    FacecamShadow,
    Mirror,
    Shrink,
    ShowCaptions,
    CaptionSize,
    CaptionPlace,
    CaptionWidth,
    Level,
    FollowPointer,
}

/// Something in the look that a number or a switch changes.
enum Place<'a> {
    Number(&'a mut f32),
    Switch(&'a mut bool),
}

impl Value {
    fn place(self, scene: &mut Scene, zoom: Option<usize>) -> Option<Place<'_>> {
        use Place::{Number, Switch};
        let (pointer, facecam) = (&mut scene.pointer, &mut scene.facecam);
        let captions = &mut scene.caption_look;
        Some(match self {
            Self::Padding => Number(&mut scene.padding),
            Self::Blur => Number(&mut scene.blur),
            Self::Shadow => Number(&mut scene.shadow),
            Self::Radius => Number(&mut scene.corner_radius),
            Self::ShowPointer => Switch(&mut pointer.is_shown),
            Self::PointerSize => Number(&mut pointer.size),
            Self::Smoothing => Number(&mut pointer.smoothing),
            Self::Sway => Number(&mut pointer.sway),
            Self::Press => Number(&mut pointer.press),
            Self::ClickSize => Number(&mut pointer.click_size),
            Self::AlwaysArrow => Switch(&mut pointer.is_always_arrow),
            Self::HideIdle => Switch(&mut pointer.hides_when_idle),
            Self::KeepSize => Switch(&mut pointer.keeps_size),
            Self::Halo => Switch(&mut pointer.has_halo),
            Self::ShowFacecam => Switch(&mut facecam.is_shown),
            Self::FacecamSize => Number(&mut facecam.size),
            Self::Roundness => Number(&mut facecam.roundness),
            Self::Softness => Number(&mut facecam.softness),
            Self::FacecamMargin => Number(&mut facecam.margin),
            Self::FacecamShadow => Number(&mut facecam.shadow),
            Self::Mirror => Switch(&mut facecam.is_mirrored),
            Self::Shrink => Switch(&mut facecam.shrinks_with_zoom),
            Self::ShowCaptions => Switch(&mut captions.are_shown),
            Self::CaptionSize => Number(&mut captions.size),
            Self::CaptionPlace => Number(&mut captions.place),
            Self::CaptionWidth => Number(&mut captions.width),
            Self::Level => Number(&mut scene.zooms.get_mut(zoom?)?.level),
            // Changed by `write`, because it is not a plain switch.
            Self::FollowPointer => return None,
        })
    }

    pub fn read(self, scene: &Scene, zoom: Option<usize>) -> f64 {
        if self == Self::FollowPointer {
            let zoom = zoom.and_then(|i| scene.zooms.get(i));
            return zoom.is_none_or(|zoom| zoom.focus == Focus::Pointer).into();
        }
        match self.place(&mut scene.clone(), zoom) {
            Some(Place::Number(number)) => (*number).into(),
            Some(Place::Switch(is_on)) => (*is_on).into(),
            None => 0.0,
        }
    }

    pub fn write(self, scene: &mut Scene, zoom: Option<usize>, value: f64) {
        if self == Self::FollowPointer {
            if let Some(zoom) = zoom.and_then(|i| scene.zooms.get_mut(i)) {
                zoom.focus = if value != 0.0 {
                    Focus::Pointer
                } else {
                    Focus::Point([0.5, 0.5])
                };
            }
            return;
        }
        match self.place(scene, zoom) {
            Some(Place::Number(number)) => *number = value as f32,
            Some(Place::Switch(is_on)) => *is_on = value != 0.0,
            None => {}
        }
    }
}

/// One of several things to choose, by the tag of its button.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Background(Background),
    Style(PointerStyle),
    Click(ClickEffect),
    ClickColor(Color),
    /// Roundness and ratio of the camera.
    Shape(f32, f32),
    Place(Point),
    Caption(CaptionStyle),
    CaptionColor(Color),
}

impl Choice {
    pub fn is_chosen(&self, scene: &Scene) -> bool {
        match self {
            Self::Background(background) => scene.background == *background,
            Self::Style(style) => scene.pointer.style == *style,
            Self::Click(click) => scene.pointer.click == *click,
            Self::ClickColor(color) => scene.pointer.click_color == *color,
            Self::Shape(roundness, ratio) => {
                let facecam = &scene.facecam;
                facecam.ratio == *ratio && facecam.roundness == *roundness
            }
            Self::Place(place) => scene.facecam.place == *place,
            Self::Caption(style) => scene.caption_look.style == *style,
            Self::CaptionColor(color) => scene.caption_look.color == *color,
        }
    }

    pub fn apply(self, scene: &mut Scene) {
        match self {
            Self::Background(background) => scene.background = background,
            Self::Style(style) => scene.pointer.style = style,
            Self::Click(click) => scene.pointer.click = click,
            Self::ClickColor(color) => scene.pointer.click_color = color,
            Self::Shape(roundness, ratio) => {
                scene.facecam.roundness = roundness;
                scene.facecam.ratio = ratio;
            }
            Self::Place(place) => scene.facecam.place = place,
            Self::Caption(style) => scene.caption_look.style = style,
            Self::CaptionColor(color) => scene.caption_look.color = color,
        }
    }
}

/// The color wells, by their tag.
pub const BACKGROUND_WELL: isize = 0;
pub const CLICK_WELL: isize = 1;
pub const CAPTION_WELL: isize = 2;

pub const TABS: [(&str, &str); 4] = [
    ("photo", "Scene"),
    ("cursorarrow", "Pointer"),
    ("video", "Camera"),
    ("captions.bubble", "Captions"),
];
/// Shown instead of a tab while a zoom is selected.
pub const ZOOM_PAGE: usize = TABS.len();

pub struct Panels {
    /// One for each tab, and the one for a zoom.
    pub pages: Vec<Retained<NSScrollView>>,
    pub values: Vec<(Value, Retained<NSControl>)>,
    pub choices: RefCell<Vec<(Choice, Retained<NSButton>)>>,
    pictures: Retained<NSStackView>,
    colors: Retained<NSStackView>,
    kinds: [Retained<NSButton>; 2],
    /// Whether pictures or colors are shown for the background.
    kind: Cell<isize>,
    pub make_captions: Retained<NSButton>,
    /// The text of the caption on screen, to correct it.
    pub caption: Retained<NSTextField>,
    pub captions_only: Vec<Retained<NSView>>,
    target: Retained<AnyObject>,
    mtm: MainThreadMarker,
}

struct Builder<'a> {
    target: &'a AnyObject,
    mtm: MainThreadMarker,
    values: Vec<(Value, Retained<NSControl>)>,
    choices: Vec<(Choice, Retained<NSButton>)>,
}

fn view(stack: Retained<NSStackView>) -> Retained<NSView> {
    Retained::into_super(stack)
}

impl Builder<'_> {
    fn add(&mut self, value: Value, control: Retained<NSControl>) {
        // SAFETY: the target implements the action, and lives as long as the app.
        unsafe {
            control.setTarget(Some(self.target));
            control.setAction(Some(sel!(changeValue:)));
        }
        control.setTag(self.values.len() as isize);
        self.values.push((value, control));
    }

    fn slider(&mut self, value: Value, name: &str, range: (f64, f64)) -> Retained<NSView> {
        let slider = slider(name, range, INNER, self.mtm);
        let row = named(name, &slider, self.mtm);
        self.add(value, Retained::into_super(slider));
        view(row)
    }

    fn switch(&mut self, value: Value, name: &str) -> Retained<NSView> {
        let (row, switch) = switch_row(name, INNER, self.mtm);
        self.add(value, Retained::into_super(switch));
        view(row)
    }

    fn picture(&mut self, choice: Choice, name: &str, size: NSSize) -> Retained<NSButton> {
        let button = picture_button(name, size, self.target, sel!(choose:), self.mtm);
        self.keep(choice, &button);
        button
    }

    fn text(&mut self, choice: Choice, name: &str, size: NSSize) -> Retained<NSButton> {
        let button = text_button(name, size, self.target, sel!(choose:), self.mtm);
        self.keep(choice, &button);
        button
    }

    fn keep(&mut self, choice: Choice, button: &Retained<NSButton>) {
        button.setTag(self.choices.len() as isize);
        self.choices.push((choice, button.clone()));
    }

    /// Colors to choose from, and one for any other color.
    fn marks(&mut self, choice: fn(Color) -> Choice, well: isize) -> Retained<NSStackView> {
        let size = NSSize::new(28.0, 28.0);
        let mut views: Vec<Retained<NSView>> = Vec::new();
        for color in MARKS {
            let button = self.picture(choice(color), "Color", size);
            button.setImage(Some(&swatch(color, color, size)));
            views.push(Retained::into_super(Retained::into_super(button)));
        }
        views.push(Retained::into_super(Retained::into_super(self.well(well))));
        let views: Vec<&NSView> = views.iter().map(|view| &**view).collect();
        stack(&views, true, 6.0, self.mtm)
    }

    fn well(&self, tag: isize) -> Retained<NSColorWell> {
        let well = NSColorWell::initWithFrame(NSColorWell::alloc(self.mtm), NSRect::ZERO);
        well.setTag(tag);
        well.setToolTip(Some(ns_string!("Any other color")));
        well.widthAnchor()
            .constraintEqualToConstant(30.0)
            .setActive(true);
        well.heightAnchor()
            .constraintEqualToConstant(28.0)
            .setActive(true);
        // SAFETY: the target implements the action, and lives as long as the app.
        unsafe {
            well.setTarget(Some(self.target));
            well.setAction(Some(sel!(pickColor:)));
        }
        well
    }

    /// A page with a title and its rows.
    fn page(&self, name: &str, rows: &[Retained<NSView>]) -> Retained<NSScrollView> {
        let title = label(name, 15.0, true, 1.0, self.mtm);
        let mut views: Vec<&NSView> = vec![&title];
        views.extend(rows.iter().map(|row| -> &NSView { row }));
        let list = stack(&views, false, 18.0, self.mtm);
        scrolling(&list, WIDTH, MARGIN, self.mtm)
    }
}

impl Panels {
    /// `target` gets the actions of all controls.
    pub fn new(target: &AnyObject, has_facecam: bool, mtm: MainThreadMarker) -> Self {
        let mut b = Builder {
            target,
            mtm,
            values: Vec::new(),
            choices: Vec::new(),
        };
        let half = NSSize::new((INNER - 6.0) / 2.0, 30.0);
        let quarter = NSSize::new((INNER - 18.0) / 4.0, 28.0);

        // Scene. The pictures come later, because making them takes a moment.
        let kinds = ["Pictures", "Colors"]
            .map(|name| text_button(name, half, target, sel!(chooseBackgroundKind:), mtm));
        kinds[0].setTag(0);
        kinds[1].setTag(1);
        let pictures = stack(&[], false, 6.0, mtm);
        let mut tiles = Vec::new();
        for (from, to) in GRADIENTS {
            let background = Background::Gradient {
                from,
                to,
                angle: 45.0,
            };
            let button = b.picture(Choice::Background(background), "Gradient", TILE);
            button.setImage(Some(&swatch(from, to, TILE)));
            tiles.push(button);
        }
        for color in COLORS {
            let background = Background::Color(color);
            let button = b.picture(Choice::Background(background), "Color", TILE);
            button.setImage(Some(&swatch(color, color, TILE)));
            tiles.push(button);
        }
        let other = label("Any other color", 12.0, false, 0.75, mtm);
        let other = stack(&[&other, &b.well(BACKGROUND_WELL)], true, 10.0, mtm);
        let colors = stack(&[&grid(&tiles, 5, 6.0, mtm), &other], false, 10.0, mtm);
        let kind = stack(&[&kinds[0], &kinds[1]], true, 6.0, mtm);
        let scene = [
            view(kind),
            view(pictures.clone()),
            view(colors.clone()),
            b.slider(Value::Padding, "Padding", (0.0, 0.3)),
            b.slider(Value::Blur, "Background blur", (0.0, 1.0)),
            b.slider(Value::Shadow, "Shadow", (0.0, 1.0)),
            b.slider(Value::Radius, "Corner radius", (0.0, 0.12)),
        ];
        let scene = b.page("Scene", &scene);

        // Pointer.
        let styles = [
            (PointerStyle::System, "macOS"),
            (PointerStyle::Bold, "Bold"),
            (PointerStyle::Inverted, "Inverted"),
            (PointerStyle::Touch, "Touch"),
            (PointerStyle::Dot, "Dot"),
        ];
        let size = NSSize::new(43.0, 43.0);
        let styles = styles.map(|(style, name)| b.picture(Choice::Style(style), name, size));
        let clicks = [
            (ClickEffect::None, "None"),
            (ClickEffect::Ripple, "Ripple"),
            (ClickEffect::Pulse, "Pulse"),
            (ClickEffect::Burst, "Burst"),
        ];
        let clicks = clicks.map(|(click, name)| b.text(Choice::Click(click), name, quarter));
        let pointer = [
            b.switch(Value::ShowPointer, "Show the pointer"),
            view(named("Style", &grid(&styles, 5, 6.0, mtm), mtm)),
            b.slider(Value::PointerSize, "Size", (0.5, 6.0)),
            b.slider(Value::Smoothing, "Smoothing", (0.0, 1.0)),
            b.slider(Value::Sway, "Sway", (0.0, 1.0)),
            view(named("Clicks", &grid(&clicks, 4, 6.0, mtm), mtm)),
            view(b.marks(Choice::ClickColor, CLICK_WELL)),
            b.slider(Value::ClickSize, "Click size", (0.4, 2.5)),
            b.slider(Value::Press, "Press down on clicks", (0.0, 1.0)),
            b.switch(Value::HideIdle, "Hide when it stands still"),
            b.switch(Value::KeepSize, "Same size while zoomed in"),
            b.switch(Value::AlwaysArrow, "Always an arrow"),
            b.switch(Value::Halo, "Light around the pointer"),
        ];
        let pointer = b.page("Pointer", &pointer);

        // Camera.
        let shapes = [
            ("Circle", 1.0, 1.0),
            ("Square", 0.25, 1.0),
            ("Wide", 0.18, 0.5625),
            ("Tall", 0.18, 1.4),
        ];
        let shapes =
            shapes.map(|(name, round, ratio)| b.text(Choice::Shape(round, ratio), name, quarter));
        let third = NSSize::new((INNER - 12.0) / 3.0, 32.0);
        let mut places = Vec::new();
        for (y, row) in [(0.0, "Top"), (0.5, "Middle"), (1.0, "Bottom")] {
            for (x, column) in [(0.0, "left"), (0.5, "center"), (1.0, "right")] {
                let name = format!("{row} {column}");
                let button = b.picture(Choice::Place([x, y]), &name, third);
                button.setImage(Some(&small_symbol("circle.fill")));
                button.setImageScaling(NSImageScaling::ScaleNone);
                button.setContentTintColor(Some(&grey(0.5)));
                places.push(button);
            }
        }
        let camera = [
            b.switch(Value::ShowFacecam, "Show the camera"),
            view(named("Shape", &grid(&shapes, 4, 6.0, mtm), mtm)),
            view(named("Place", &grid(&places, 3, 6.0, mtm), mtm)),
            b.slider(Value::FacecamSize, "Size", (0.1, 0.8)),
            b.slider(Value::Roundness, "Roundness", (0.0, 1.0)),
            b.slider(Value::Softness, "Soft edge", (0.0, 1.0)),
            b.slider(Value::FacecamMargin, "Distance from the edge", (0.0, 0.15)),
            b.slider(Value::FacecamShadow, "Shadow", (0.0, 1.0)),
            b.switch(Value::Mirror, "Mirror"),
            b.switch(Value::Shrink, "Smaller while zoomed in"),
        ];
        let camera = if has_facecam {
            b.page("Camera", &camera)
        } else {
            let text = "This recording has no camera. Turn on the camera in the control bar before \
                        you record.";
            let text = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
            text.setTextColor(Some(&grey(0.6)));
            text.setPreferredMaxLayoutWidth(INNER);
            let text = Retained::into_super(Retained::into_super(text));
            b.page("Camera", &[text])
        };

        // Captions.
        let size = NSSize::new(half.width, 40.0);
        let looks = [
            (CaptionStyle::Classic, "Classic"),
            (CaptionStyle::Karaoke, "Karaoke"),
            (CaptionStyle::Marker, "Marker"),
            (CaptionStyle::Loud, "Loud"),
            (CaptionStyle::Reveal, "Reveal"),
            (CaptionStyle::Typewriter, "Typewriter"),
            (CaptionStyle::Neon, "Neon"),
            (CaptionStyle::Paper, "Paper"),
            (CaptionStyle::Minimal, "Minimal"),
            (CaptionStyle::Cinema, "Cinema"),
        ];
        let looks = looks.map(|(style, name)| b.picture(Choice::Caption(style), name, size));
        let make = text_button(
            "Make Captions",
            NSSize::new(INNER, 34.0),
            target,
            sel!(makeCaptions:),
            mtm,
        );
        crate::home::color_view(&make, &crate::home::accent(), 8.0);
        make.setContentTintColor(Some(&grey(1.0)));
        let hint = "macOS turns speech into text on this Mac. Nothing is uploaded.";
        let hint = NSTextField::wrappingLabelWithString(&NSString::from_str(hint), mtm);
        hint.setTextColor(Some(&grey(0.55)));
        hint.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        hint.setPreferredMaxLayoutWidth(INNER);
        let caption = NSTextField::initWithFrame(NSTextField::alloc(mtm), NSRect::ZERO);
        caption.setPlaceholderString(Some(ns_string!("No caption at this moment")));
        caption
            .widthAnchor()
            .constraintEqualToConstant(INNER)
            .setActive(true);
        // SAFETY: the target implements the action, and lives as long as the app.
        unsafe {
            caption.setTarget(Some(target));
            caption.setAction(Some(sel!(changeCaption:)));
        }
        let remove = text_button(
            "Remove This Caption",
            half,
            target,
            sel!(removeCaption:),
            mtm,
        );
        let save = text_button("Save as SRT…", half, target, sel!(saveCaptions:), mtm);
        let captions_only = [
            b.switch(Value::ShowCaptions, "Show captions"),
            view(named("Caption on screen", &caption, mtm)),
            view(stack(&[&remove, &save], true, 6.0, mtm)),
        ];
        let look = [
            view(named("Style", &grid(&looks, 2, 6.0, mtm), mtm)),
            view(named(
                "Color of the spoken word",
                &b.marks(Choice::CaptionColor, CAPTION_WELL),
                mtm,
            )),
            b.slider(Value::CaptionSize, "Size", (0.5, 2.5)),
            b.slider(Value::CaptionPlace, "Height", (0.0, 1.0)),
            b.slider(Value::CaptionWidth, "Longest line", (0.3, 0.95)),
        ];
        let mut rows: Vec<Retained<NSView>> = vec![
            Retained::into_super(Retained::into_super(make.clone())),
            Retained::into_super(Retained::into_super(hint)),
        ];
        rows.extend(captions_only.iter().chain(&look).cloned());
        let captions = b.page("Captions", &rows);

        let remove = text_button(
            "Remove Zoom",
            NSSize::new(INNER, 30.0),
            target,
            sel!(removeSelected:),
            mtm,
        );
        let zoom = [
            b.slider(Value::Level, "How close", (1.1, 5.0)),
            b.switch(Value::FollowPointer, "Follow the pointer"),
            Retained::into_super(Retained::into_super(remove)),
        ];
        let zoom = b.page("Zoom", &zoom);

        let panels = Self {
            pages: vec![scene, pointer, camera, captions, zoom],
            values: b.values,
            choices: RefCell::new(b.choices),
            pictures,
            colors,
            kinds,
            kind: Cell::new(0),
            make_captions: make,
            caption,
            captions_only: captions_only.into(),
            target: target.retain(),
            mtm,
        };
        panels.show_kind(0);
        panels
    }

    /// Shows the pictures or the colors for the background.
    pub fn show_kind(&self, kind: isize) {
        self.kind.set(kind);
        self.pictures.setHidden(kind != 0);
        self.colors.setHidden(kind == 0);
        for button in &self.kinds {
            mark(button, button.tag() == kind);
        }
    }

    /// Draws the samples, and loads small versions of pictures in the background.
    pub fn fill(&self, scene: &Scene) {
        let samples = Samples::new();
        self.fill_pictures(samples.as_ref());
        let Some(samples) = samples else {
            return;
        };
        for (choice, button) in &*self.choices.borrow() {
            let image = match choice {
                Choice::Style(style) => samples.pointer(*style, scene.pointer.click_color),
                Choice::Caption(style) => samples.caption(*style, scene.caption_look.color, 700.0),
                _ => continue,
            };
            if let Some(image) = &image {
                // As large as fits, with some space around it.
                let room = button.fittingSize();
                let size = image.size();
                let scale =
                    ((room.width - 12.0) / size.width).min((room.height - 12.0) / size.height);
                image.setSize(NSSize::new(size.width * scale, size.height * scale));
            }
            button.setImageScaling(NSImageScaling::ScaleNone);
            button.setImage(image.as_deref());
        }
    }

    /// Lists the wallpapers: ours, the user's own, and those of macOS.
    pub fn fill_pictures(&self, samples: Option<&Samples>) {
        for row in self.pictures.arrangedSubviews() {
            row.removeFromSuperview();
        }
        let mut choices = self.choices.borrow_mut();
        // Tags are places in this list, so the old pictures stay in it without a button on screen.
        let target = &*self.target;
        let add = icon_button(
            "plus",
            "Add a picture",
            TILE,
            target,
            sel!(chooseImage:),
            self.mtm,
        );
        crate::home::color_view(&add, &grey(0.17), 7.0);
        let mut tiles = vec![add];
        let mut tile = |background: Background, name: &str| {
            let button = picture_button(name, TILE, target, sel!(choose:), self.mtm);
            button.setTag(choices.len() as isize);
            choices.push((Choice::Background(background), button.clone()));
            tiles.push(button.clone());
            button
        };
        for number in 0..editor::render::WAVES.len() {
            let button = tile(Background::Waves(number), "Wallpaper");
            let pixels = (TILE.width as usize * 2, TILE.height as usize * 2);
            fill_button(
                &button,
                samples.and_then(|s| s.wallpaper(number, pixels)).as_deref(),
            );
        }
        let files = library::wallpapers();
        let mut waiting: Vec<(PathBuf, isize)> = Vec::new();
        for file in files {
            let name = file
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let button = tile(Background::Image(file.clone()), &name);
            waiting.push((file, button.tag()));
        }
        self.pictures
            .addArrangedSubview(&grid(&tiles, 5, 6.0, self.mtm));
        std::thread::spawn(move || {
            for (file, tag) in waiting {
                let side = 2 * TILE.width as i32;
                let picture = autoreleasepool(|_| editor::samples::picture(&file, side));
                if let Some(picture) = picture.map(crate::home::Made) {
                    crate::studio::on_main(move |studio| studio.show_picture(tag, picture));
                }
            }
        });
    }

    pub fn show_picture(&self, tag: isize, picture: &crate::home::Made) {
        let image = NSImage::initWithCGImage_size(NSImage::alloc(), &picture.0, NSSize::ZERO);
        if let Some((_, button)) = self.choices.borrow().get(tag as usize) {
            fill_button(button, Some(&image));
        }
    }

    /// Makes all controls show what is set.
    pub fn show(&self, scene: &Scene, zoom: Option<usize>) {
        self.show_kind(self.kind.get());
        for (value, control) in &self.values {
            control.setDoubleValue(value.read(scene, zoom));
        }
        for (choice, button) in &*self.choices.borrow() {
            mark(button, choice.is_chosen(scene));
        }
        for row in &self.captions_only {
            row.setHidden(scene.captions.is_empty());
        }
    }
}

/// Shows a picture that fills the whole button, whatever its shape.
fn fill_button(button: &NSButton, image: Option<&NSImage>) {
    let Some(image) = image else {
        return;
    };
    let image = image.retain();
    let draw = RcBlock::new(move |area: NSRect| {
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, 7.0, 7.0).addClip();
        let own = image.size();
        let scale = (area.size.width / own.width).max(area.size.height / own.height);
        let size = NSSize::new(own.width * scale, own.height * scale);
        let x = area.mid().x - size.width / 2.0;
        let y = area.mid().y - size.height / 2.0;
        image.drawInRect(NSRect::new(NSPoint::new(x, y), size));
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(TILE, false, &draw);
    button.setImage(Some(&image));
}

/// The colors of a well.
pub fn color_of(well: &NSColorWell) -> Option<Color> {
    let color = well
        .color()
        .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    Some([
        color.redComponent() as f32,
        color.greenComponent() as f32,
        color.blueComponent() as f32,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_reads_what_it_wrote() {
        let mut scene = Scene {
            zooms: vec![Zoom {
                start: 0.0,
                end: 1.0,
                level: 2.0,
                focus: Focus::Pointer,
            }],
            ..Scene::default()
        };
        use Value::*;
        for value in [
            Padding,
            Blur,
            Shadow,
            Radius,
            ShowPointer,
            PointerSize,
            Smoothing,
            Sway,
            Press,
            ClickSize,
            AlwaysArrow,
            HideIdle,
            KeepSize,
            Halo,
            ShowFacecam,
            FacecamSize,
            Roundness,
            Softness,
            FacecamMargin,
            FacecamShadow,
            Mirror,
            Shrink,
            ShowCaptions,
            CaptionSize,
            CaptionPlace,
            CaptionWidth,
            Level,
            FollowPointer,
        ] {
            for number in [1.0, 0.0] {
                let before = scene.clone();
                value.write(&mut scene, Some(0), number);
                assert_eq!(value.read(&scene, Some(0)), number, "{value:?}");
                assert!(before != scene || value.read(&before, Some(0)) == number);
            }
        }
        // Without a selected zoom, nothing changes.
        let before = scene.clone();
        Level.write(&mut scene, None, 3.0);
        assert_eq!(before, scene);
    }
}
