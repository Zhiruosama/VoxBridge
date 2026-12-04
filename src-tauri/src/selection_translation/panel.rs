use super::{macos, Labels};
use objc2::{define_class, rc::Retained, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSBezelStyle, NSBox, NSBoxType, NSButton, NSColor, NSFont, NSPanel,
    NSScrollView, NSStatusWindowLevel, NSTextField, NSTextView, NSTitlePosition,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSObject, NSPoint, NSRect, NSSize, NSString};

#[derive(Clone, Copy)]
pub(super) struct Anchor {
    pub(super) pointer: NSPoint,
    pub(super) selection: Option<NSRect>,
    pub(super) screen: NSRect,
}

pub(super) enum Content<'a> {
    Offer,
    Loading,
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

        #[unsafe(method(closeTranslation:))]
        fn close_translation(&self, _sender: &NSButton) {
            macos::dismiss();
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

    pub(super) fn show(&self, anchor: Anchor, labels: &Labels, content: Content<'_>) {
        let mtm = self.window.mtm();
        let offer = matches!(content, Content::Offer);
        let frame = placement(anchor, offer);
        let NSSize { width, height } = frame.size;
        let background = NSBox::initWithFrame(NSBox::alloc(mtm), rect(0.0, 0.0, width, height));
        background.setBoxType(NSBoxType::Custom);
        background.setTitlePosition(NSTitlePosition::NoTitle);
        background.setCornerRadius(if offer { 11.0 } else { 15.0 });
        background.setBorderWidth(1.0);
        background.setBorderColor(&NSColor::separatorColor());
        background.setFillColor(&NSColor::windowBackgroundColor());
        background.setContentViewMargins(NSSize::new(0.0, 0.0));
        let body = background
            .contentView()
            .expect("AppKit initializes the NSBox content view");

        let button = |title: &str, action, frame| {
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(title),
                    Some(&self.actions),
                    Some(action),
                    mtm,
                )
            };
            button.setBezelStyle(NSBezelStyle::Push);
            button.setFrame(frame);
            body.addSubview(&button);
        };

        if offer {
            button(
                &labels.translate,
                sel!(translate:),
                rect(6.0, 5.0, width - 12.0, height - 10.0),
            );
        } else {
            let target = NSTextField::labelWithString(&NSString::from_str(&labels.target), mtm);
            target.setTextColor(Some(&NSColor::secondaryLabelColor()));
            target.setFrame(rect(14.0, height - 37.0, width - 130.0, 21.0));
            body.addSubview(&target);
            button(
                &labels.close,
                sel!(closeTranslation:),
                rect(width - 108.0, height - 40.0, 96.0, 28.0),
            );

            let message = match content {
                Content::Loading => &labels.translating,
                Content::Failed => {
                    button(
                        &labels.retry,
                        sel!(translate:),
                        rect(width - 134.0, 10.0, 122.0, 28.0),
                    );
                    &labels.failed
                }
                Content::Result(text) => {
                    button(
                        &labels.copy,
                        sel!(copyTranslation:),
                        rect(width - 134.0, 10.0, 122.0, 28.0),
                    );
                    text
                }
                Content::Offer => unreachable!(),
            };
            let scroll = NSScrollView::initWithFrame(
                NSScrollView::alloc(mtm),
                rect(10.0, 43.0, width - 20.0, height - 88.0),
            );
            scroll.setDrawsBackground(false);
            scroll.setHasVerticalScroller(true);
            scroll.setAutohidesScrollers(true);
            let size = scroll.contentSize();
            let text = NSTextView::initWithFrame(
                NSTextView::alloc(mtm),
                rect(0.0, 0.0, size.width, size.height),
            );
            text.setEditable(false);
            text.setSelectable(false);
            text.setDrawsBackground(false);
            text.setFont(Some(&NSFont::systemFontOfSize(15.0)));
            text.setTextColor(Some(&NSColor::labelColor()));
            text.setHorizontallyResizable(false);
            text.setVerticallyResizable(true);
            text.setTextContainerInset(NSSize::new(0.0, 3.0));
            if let Some(container) = unsafe { text.textContainer() } {
                container.setWidthTracksTextView(true);
                container.setContainerSize(NSSize::new(size.width, f64::MAX));
            }
            text.setString(&NSString::from_str(message));
            scroll.setDocumentView(Some(&text));
            body.addSubview(&scroll);
        }
        self.window.setFrame_display(frame, false);
        self.window.setContentView(Some(&background));
        self.window.orderFrontRegardless();
        self.window.invalidateShadow();
    }

    pub(super) fn hide(&self) {
        self.window.orderOut(None);
        self.window.setContentView(None);
    }

    pub(super) fn contains(&self, point: NSPoint) -> bool {
        self.window.isVisible() && contains(self.window.frame(), point)
    }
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

fn placement(anchor: Anchor, offer: bool) -> NSRect {
    let screen = anchor.screen;
    let gap = 8.0;
    let width = (if offer { 108.0_f64 } else { 390.0_f64 }).min(screen.size.width - 2.0 * gap);
    let height = (if offer { 38.0_f64 } else { 220.0_f64 }).min(screen.size.height - 2.0 * gap);
    let x = if offer {
        anchor.pointer.x - width / 2.0
    } else {
        anchor.pointer.x - 44.0
    };
    let (bottom, top) = anchor
        .selection
        .map_or((anchor.pointer.y, anchor.pointer.y), |rect| {
            (rect.origin.y, rect.origin.y + rect.size.height)
        });
    let min_y = screen.origin.y + gap;
    let max_y = screen.origin.y + screen.size.height - gap - height;
    let below = bottom - gap - height;
    let above = top + gap;
    let y = if below >= min_y { below } else { above };
    rect(
        x.clamp(
            screen.origin.x + gap,
            screen.origin.x + screen.size.width - gap - width,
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
    fn positions_below_selection_and_moves_above_when_at_the_dock() {
        let screen = rect(-1280.0, -200.0, 1280.0, 900.0);
        let mut anchor = Anchor {
            pointer: NSPoint::new(-34.0, 80.0),
            selection: Some(rect(-150.0, 60.0, 140.0, 28.0)),
            screen,
        };
        let offer = placement(anchor, true);
        assert_eq!(offer.origin.y + offer.size.height, 52.0);
        assert_eq!(offer.origin.x + offer.size.width, -8.0);
        anchor.pointer.y = -172.0;
        anchor.selection = Some(rect(-150.0, -180.0, 140.0, 18.0));
        let card = placement(anchor, false);
        assert_eq!(card.origin.y, -154.0);
        assert_eq!(card.origin.x + card.size.width, -8.0);
    }

    #[test]
    fn clamps_a_card_with_tall_selection_to_visible_frame() {
        let screen = rect(1400.0, 0.0, 1100.0, 800.0);
        let frame = placement(
            Anchor {
                pointer: NSPoint::new(1402.0, 30.0),
                selection: Some(rect(1402.0, -100.0, 400.0, 990.0)),
                screen,
            },
            false,
        );
        assert_eq!(frame.origin.x, 1408.0);
        assert_eq!(frame.origin.y + frame.size.height, 792.0);
    }
}
