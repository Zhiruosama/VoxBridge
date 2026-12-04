use super::{macos, Configuration, Theme};
use objc2::{
    define_class,
    rc::Retained,
    runtime::{AnyObject, Sel},
    sel, AnyThread, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSAccessibility, NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua,
    NSAppearanceNameDarkAqua, NSBackingStoreType, NSBox, NSBoxType, NSButton, NSColor,
    NSControlSize, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSMutableParagraphStyle, NSPanel, NSParagraphStyleAttributeName, NSPopUpButton, NSScrollView,
    NSStatusWindowLevel, NSStringDrawing, NSTextView, NSTitlePosition, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{
    NSAttributedString, NSDictionary, NSObject, NSPoint, NSRect, NSSize, NSString,
};

const SCREEN_MARGIN: f64 = 10.0;
const ANCHOR_GAP: f64 = 8.0;
const CARD_WIDTH: f64 = 442.0;
const INSET: f64 = 19.0;
const HEADER: f64 = 46.0;
const FOOTER: f64 = 37.0;
const MAX_BODY: f64 = 218.0;

#[derive(Clone, Copy)]
pub(super) struct Anchor {
    pub(super) pointer: NSPoint,
    pub(super) selection: Option<NSRect>,
    pub(super) screen: NSRect,
}

pub(super) enum Content<'a> {
    Offer,
    Acquiring,
    Loading,
    SelectionFailed,
    Failed,
    Result(&'a str),
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct SelectionActions;

    impl SelectionActions {
        #[unsafe(method(translate:))]
        fn translate(&self, _sender: &NSButton) {
            macos::translate();
        }

        #[unsafe(method(copyTranslation:))]
        fn copy_translation(&self, _sender: &NSButton) {
            macos::copy_translation();
        }

        #[unsafe(method(changeTarget:))]
        fn change_target(&self, sender: &NSPopUpButton) {
            if let Ok(index) = usize::try_from(sender.indexOfSelectedItem()) {
                macos::select_target(index);
            }
        }
    }
);

pub(super) struct Panel {
    window: Retained<NSPanel>,
    actions: Retained<SelectionActions>,
}

impl Panel {
    pub(super) fn new(mtm: MainThreadMarker) -> Self {
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            rect(0.0, 0.0, 100.0, 40.0),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        unsafe { window.setReleasedWhenClosed(false) };
        window.setBecomesKeyOnlyIfNeeded(true);
        window.setFloatingPanel(true);
        window.setHidesOnDeactivate(false);
        window.setLevel(NSStatusWindowLevel);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Transient
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(true);
        let actions = unsafe { objc2::msg_send![SelectionActions::alloc(mtm), init] };
        Self { window, actions }
    }

    pub(super) fn show(
        &self,
        anchor: Anchor,
        configuration: &Configuration,
        target: usize,
        content: Content<'_>,
    ) {
        let appearance = match configuration.theme {
            Theme::Light => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }),
            Theme::Dark => NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }),
            Theme::System => None,
        };
        self.window.setAppearance(appearance.as_deref());

        if matches!(content, Content::Offer) {
            let button = self.button(&configuration.labels.translate, sel!(translate:), 14.0);
            let size = NSSize::new(button.frame().size.width + 30.0, 34.0);
            let frame = placement(anchor, bounded_size(anchor.screen, size), true);
            let background = self.surface(frame.size, 11.0);
            button.setFrame(rect(0.0, 0.0, frame.size.width, frame.size.height));
            install(&self.window, frame, &background, &[&button]);
            return;
        }

        let labels = &configuration.labels;
        let (message, action) = match content {
            Content::Loading | Content::Acquiring => (labels.translating.as_str(), None),
            Content::SelectionFailed => (
                labels.selection_failed.as_str(),
                Some((&labels.retry, sel!(translate:))),
            ),
            Content::Failed => (
                labels.failed.as_str(),
                Some((&labels.retry, sel!(translate:))),
            ),
            Content::Result(text) => (text, Some((&labels.copy, sel!(copyTranslation:)))),
            Content::Offer => unreachable!(),
        };
        let width = bounded_size(anchor.screen, NSSize::new(CARD_WIDTH, 1.0)).width;

        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(self.window.mtm()),
            rect(0.0, 0.0, 100.0, 25.0),
            false,
        );
        popup.setBordered(false);
        popup.setControlSize(NSControlSize::Small);
        let menu_font = NSFont::systemFontOfSize(13.0);
        popup.setFont(Some(&menu_font));
        popup.setAutoenablesItems(false);
        popup.setEnabled(!matches!(content, Content::Acquiring));
        popup.setAccessibilityLabel(Some(&NSString::from_str(&labels.target_language)));
        for language in &configuration.languages {
            popup.addItemWithTitle(&NSString::from_str(&language.label));
        }
        popup.selectItemAtIndex(target as isize);
        let menu_attributes: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(unsafe { &[NSFontAttributeName] }, &[&**menu_font]);
        let title_width = unsafe { popup.title().sizeWithAttributes(Some(&menu_attributes)) }.width;
        let popup_width = (title_width.ceil() + 30.0).clamp(62.0, width - 2.0 * INSET);
        unsafe {
            popup.setTarget(Some(&self.actions));
            popup.setAction(Some(sel!(changeTarget:)));
        }

        let (text, text_height) = self.body_text(
            message,
            width - 2.0 * INSET,
            !matches!(content, Content::Result(_)),
        );
        let footer = if action.is_some() { FOOTER } else { 17.0 };
        let body_height = text_height.clamp(23.0, MAX_BODY);
        let size = bounded_size(
            anchor.screen,
            NSSize::new(width, HEADER + body_height + footer),
        );
        let frame = placement(anchor, size, false);
        let height = size.height;
        let body_height = height - HEADER - footer;

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.window.mtm()),
            rect(INSET, footer, width - 2.0 * INSET, body_height),
        );
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(text_height > body_height);
        scroll.setAutohidesScrollers(true);
        text.setFrameSize(NSSize::new(
            scroll.contentSize().width,
            text_height.max(body_height),
        ));
        scroll.setDocumentView(Some(&text));
        popup.setFrame(rect(
            width - INSET - popup_width,
            height - 36.0,
            popup_width,
            25.0,
        ));

        let background = self.surface(size, 16.0);
        let button = action.map(|(title, selector)| {
            let button = self.button(title, selector, 13.0);
            let button_width = button.frame().size.width + 14.0;
            button.setFrame(rect(width - INSET - button_width, 8.0, button_width, 23.0));
            button
        });
        let mut controls: Vec<&objc2_app_kit::NSView> = vec![&scroll, &popup];
        if let Some(button) = &button {
            controls.push(button);
        }
        install(&self.window, frame, &background, &controls);
    }

    fn button(&self, title: &str, action: Sel, font_size: f64) -> Retained<NSButton> {
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(title),
                Some(&self.actions),
                Some(action),
                self.window.mtm(),
            )
        };
        button.setBordered(false);
        button.setFont(Some(&NSFont::systemFontOfSize(font_size)));
        button.sizeToFit();
        button
    }

    fn surface(&self, size: NSSize, radius: f64) -> Retained<NSBox> {
        let background = NSBox::initWithFrame(
            NSBox::alloc(self.window.mtm()),
            NSRect::new(NSPoint::ZERO, size),
        );
        background.setBoxType(NSBoxType::Custom);
        background.setTitlePosition(NSTitlePosition::NoTitle);
        background.setCornerRadius(radius);
        background.setBorderWidth(0.5);
        background.setBorderColor(&NSColor::quaternaryLabelColor());
        background.setFillColor(&NSColor::controlBackgroundColor());
        background.setContentViewMargins(NSSize::ZERO);
        background
    }

    fn body_text(&self, message: &str, width: f64, muted: bool) -> (Retained<NSTextView>, f64) {
        let text =
            NSTextView::initUsingTextLayoutManager(NSTextView::alloc(self.window.mtm()), false);
        text.setFrameSize(NSSize::new(width, 24.0));
        text.setEditable(false);
        text.setSelectable(false);
        text.setDrawsBackground(false);
        text.setHorizontallyResizable(false);
        text.setVerticallyResizable(true);
        text.setTextContainerInset(NSSize::ZERO);
        let paragraph = NSMutableParagraphStyle::new();
        paragraph.setLineSpacing(5.0);
        paragraph.setParagraphSpacing(6.0);
        let font = NSFont::systemFontOfSize(16.0);
        let color = if muted {
            NSColor::secondaryLabelColor()
        } else {
            NSColor::labelColor()
        };
        let attributes: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(
            unsafe {
                &[
                    NSFontAttributeName,
                    NSParagraphStyleAttributeName,
                    NSForegroundColorAttributeName,
                ]
            },
            &[&**font, &**paragraph, &**color],
        );
        let attributed = unsafe {
            NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &NSString::from_str(message),
                Some(&attributes),
            )
        };
        // This view is initialized with TextKit 1 and owns its text system.
        let (storage, layout, container) = unsafe {
            (
                text.textStorage(),
                text.layoutManager(),
                text.textContainer(),
            )
        };
        let (Some(storage), Some(layout), Some(container)) = (storage, layout, container) else {
            text.setString(&NSString::from_str(message));
            return (text, MAX_BODY);
        };
        container.setLineFragmentPadding(0.0);
        container.setContainerSize(NSSize::new(width, f64::MAX));
        container.setWidthTracksTextView(true);
        storage.setAttributedString(&attributed);
        layout.ensureLayoutForTextContainer(&container);
        let height = layout
            .usedRectForTextContainer(&container)
            .size
            .height
            .ceil();
        (text, height)
    }

    pub(super) fn hide(&self) {
        self.window.orderOut(None);
        self.window.setContentView(None);
    }

    pub(super) fn contains(&self, point: NSPoint) -> bool {
        self.window.isVisible() && contains(self.window.frame(), point)
    }
}

fn install(
    window: &NSPanel,
    frame: NSRect,
    background: &NSBox,
    controls: &[&objc2_app_kit::NSView],
) {
    let body = background
        .contentView()
        .expect("AppKit initializes the NSBox content view");
    for control in controls {
        body.addSubview(control);
    }
    window.setFrame_display(frame, false);
    window.setContentView(Some(background));
    window.orderFrontRegardless();
    window.invalidateShadow();
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

pub(super) fn contains(rect: NSRect, point: NSPoint) -> bool {
    point.x >= rect.origin.x
        && point.x < rect.origin.x + rect.size.width
        && point.y >= rect.origin.y
        && point.y < rect.origin.y + rect.size.height
}

fn bounded_size(screen: NSRect, size: NSSize) -> NSSize {
    NSSize::new(
        size.width.min(screen.size.width - 2.0 * SCREEN_MARGIN),
        size.height.min(screen.size.height - 2.0 * SCREEN_MARGIN),
    )
}

fn placement(anchor: Anchor, size: NSSize, offer: bool) -> NSRect {
    let screen = anchor.screen;
    let NSSize { width, height } = size;
    let x = if offer {
        anchor.pointer.x - width / 2.0
    } else {
        anchor
            .selection
            .map_or(anchor.pointer.x - INSET, |selection| {
                selection
                    .origin
                    .x
                    .max(anchor.pointer.x - width + 2.0 * INSET)
            })
    };
    let (bottom, top) = anchor
        .selection
        .map_or((anchor.pointer.y, anchor.pointer.y), |rect| {
            (rect.origin.y, rect.origin.y + rect.size.height)
        });
    let min_y = screen.origin.y + SCREEN_MARGIN;
    let max_y = screen.origin.y + screen.size.height - SCREEN_MARGIN - height;
    let below = bottom - ANCHOR_GAP - height;
    let above = top + ANCHOR_GAP;
    let y = if below >= min_y || (above > max_y && bottom - min_y > max_y + height - top) {
        below
    } else {
        above
    };
    rect(
        x.clamp(
            screen.origin.x + SCREEN_MARGIN,
            screen.origin.x + screen.size.width - SCREEN_MARGIN - width,
        ),
        y.clamp(min_y, max_y),
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_the_offer_near_the_pointer_and_aligns_the_card_with_the_selection() {
        let anchor = Anchor {
            pointer: NSPoint::new(-34.0, 80.0),
            selection: Some(rect(-530.0, 60.0, 520.0, 28.0)),
            screen: rect(-1280.0, -200.0, 1280.0, 900.0),
        };
        let offer = placement(anchor, NSSize::new(80.0, 34.0), true);
        assert_eq!(offer.origin.y + offer.size.height, 52.0);
        assert_eq!(offer.origin.x + offer.size.width, -10.0);
        let card = placement(anchor, NSSize::new(CARD_WIDTH, 140.0), false);
        assert_eq!(card.origin.x + card.size.width, -10.0);
        assert_eq!(card.origin.y + card.size.height, 52.0);
    }

    #[test]
    fn moves_the_card_above_the_selection_if_it_would_cover_the_dock() {
        let card = placement(
            Anchor {
                pointer: NSPoint::new(410.0, 29.0),
                selection: Some(rect(80.0, 20.0, 350.0, 16.0)),
                screen: rect(0.0, 0.0, 1000.0, 700.0),
            },
            NSSize::new(CARD_WIDTH, 180.0),
            false,
        );
        assert_eq!(card.origin.x, 80.0);
        assert_eq!(card.origin.y, 44.0);
    }
}
