use objc2_core_foundation::{CFBoolean, CFGetTypeID, CFRetained, CFString, CFType};
use objc2_foundation::{NSPoint, NSRect};
use std::{
    collections::HashMap,
    ffi::c_void,
    ptr::NonNull,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct Source {
    pub(super) pid: i32,
    pub(super) launch_date: Option<u64>,
}

pub(super) enum Lookup {
    Selected(Selection),
    Waiting(Duration),
    Unavailable,
}

#[derive(Default)]
pub(super) struct Reader {
    // A repeated enable restarts Electron's delay. Remember requests per launch.
    enabled: Mutex<HashMap<Source, Instant>>,
}

const AX_READ_BUDGET: Duration = Duration::from_millis(300);
const WEB_READY_DELAY: Duration = Duration::from_millis(2200);
const MAX_ANCESTORS: usize = 32;
pub(super) const AX_DOCUMENT_PROOF_LIMIT: usize = crate::providers::TEXT_TRANSLATION_LIMIT * 4;

pub(super) struct Selection {
    pub(super) text: String,
    pub(super) needs_clipboard: bool,
    // Quartz coordinates, with Y increasing down from the primary display's top edge.
    pub(super) bounds: Option<NSRect>,
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> *mut CFType;
    fn AXUIElementGetTypeID() -> usize;
    fn AXUIElementSetMessagingTimeout(element: &CFType, seconds: f32) -> i32;
    fn AXUIElementCopyElementAtPosition(
        application: &CFType,
        x: f32,
        y: f32,
        element: *mut *mut CFType,
    ) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: &CFType,
        attribute: &CFString,
        result: *mut *mut CFType,
    ) -> i32;
    fn AXUIElementIsAttributeSettable(
        element: &CFType,
        attribute: &CFString,
        settable: *mut u8,
    ) -> i32;
    fn AXUIElementSetAttributeValue(element: &CFType, attribute: &CFString, value: &CFType) -> i32;
    fn AXUIElementCopyParameterizedAttributeValue(
        element: &CFType,
        attribute: &CFString,
        parameter: &CFType,
        result: *mut *mut CFType,
    ) -> i32;
    fn AXValueGetTypeID() -> usize;
    fn AXValueGetValue(value: &CFType, kind: u32, out: *mut c_void) -> bool;
}

pub(super) fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

fn copy_value(copy: impl FnOnce(*mut *mut CFType) -> i32) -> Option<CFRetained<CFType>> {
    let mut out = std::ptr::null_mut();
    (copy(&mut out) == 0).then_some(())?;
    // Copy/Create calls return an owned Core Foundation reference.
    NonNull::new(out).map(|out| unsafe { CFRetained::from_raw(out) })
}

fn attribute(element: &CFType, attribute: &str) -> Option<CFRetained<CFType>> {
    let attribute = CFString::from_str(attribute);
    copy_value(|out| unsafe { AXUIElementCopyAttributeValue(element, &attribute, out) })
}

fn parameterized(
    element: &CFType,
    attribute: &str,
    parameter: &CFType,
) -> Option<CFRetained<CFType>> {
    let attribute = CFString::from_str(attribute);
    copy_value(|out| unsafe {
        AXUIElementCopyParameterizedAttributeValue(element, &attribute, parameter, out)
    })
}

fn element_attribute(element: &CFType, name: &str) -> Option<CFRetained<CFType>> {
    let value = attribute(element, name)?;
    prepare_element(value)
}

fn prepare_element(value: CFRetained<CFType>) -> Option<CFRetained<CFType>> {
    if CFGetTypeID(Some(&value)) != unsafe { AXUIElementGetTypeID() } {
        return None;
    }
    // The SDK applies this timeout to each AX reference individually.
    unsafe { AXUIElementSetMessagingTimeout(&value, 0.10) };
    Some(value)
}

fn string_attribute(element: &CFType, name: &str) -> Option<String> {
    Some(
        attribute(element, name)?
            .downcast::<CFString>()
            .ok()?
            .to_string(),
    )
}

fn is_attribute(element: &CFType, name: &str, expected: &str) -> bool {
    string_attribute(element, name).as_deref() == Some(expected)
}

fn secure(element: &CFType) -> bool {
    is_attribute(element, "AXSubrole", "AXSecureTextField")
}

fn bounds(value: &CFType) -> Option<NSRect> {
    let mut rect = NSRect::default();
    // kAXValueCGRectType is 3 in AXValue.h.
    if CFGetTypeID(Some(value)) != unsafe { AXValueGetTypeID() }
        || !unsafe { AXValueGetValue(value, 3, (&mut rect as *mut NSRect).cast()) }
    {
        return None;
    }
    [
        rect.origin.x,
        rect.origin.y,
        rect.size.width,
        rect.size.height,
    ]
    .into_iter()
    .all(f64::is_finite)
    .then_some(rect)
    .filter(|rect| rect.size.width > 0.0 && rect.size.height > 0.0)
}

fn text(value: CFRetained<CFType>, max: usize) -> Option<String> {
    let value = value.downcast::<CFString>().ok()?;
    if value.length() > (max * 2) as isize {
        return None;
    }
    let text = value.to_string();
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().take(max + 1).count() > max {
        return None;
    }
    if trimmed.len() == text.len() {
        Some(text)
    } else {
        Some(trimmed.to_owned())
    }
}

fn anchored(
    text: String,
    bounds: Option<NSRect>,
    point: NSPoint,
    pointer_in_document: bool,
) -> Option<Selection> {
    if let Some(rect) = bounds {
        // Leave room for a mouse-up just past the last glyph.
        let tolerance = 32.0;
        if point.x < rect.origin.x - tolerance
            || point.x > rect.origin.x + rect.size.width + tolerance
            || point.y < rect.origin.y - tolerance
            || point.y > rect.origin.y + rect.size.height + tolerance
        {
            return None;
        }
    } else if !pointer_in_document {
        // Avoid translating an old selection in a different focused control.
        return None;
    }
    Some(Selection {
        text,
        bounds,
        needs_clipboard: false,
    })
}

fn standard_selection(
    element: &CFType,
    point: NSPoint,
    hit: bool,
    web_area: bool,
) -> Option<Selection> {
    let raw = attribute(element, "AXSelectedText")?;
    let needs_clipboard = web_area
        || matches!(
            string_attribute(element, "AXRole").as_deref(),
            Some("AXDocument" | "AXGroup" | "AXLayoutArea" | "AXScrollArea" | "AXWebArea")
        );
    let limit = if needs_clipboard {
        AX_DOCUMENT_PROOF_LIMIT
    } else {
        crate::providers::TEXT_TRANSLATION_LIMIT
    };
    let text = text(raw, limit)?;
    let bounds = attribute(element, "AXSelectedTextRange")
        .and_then(|range| parameterized(element, "AXBoundsForRange", &range))
        .and_then(|value| bounds(&value));
    let mut selection = anchored(text, bounds, point, hit)?;
    selection.needs_clipboard = needs_clipboard;
    Some(selection)
}

fn document_selection(element: &CFType, point: NSPoint, hit: bool) -> Option<Selection> {
    let range = attribute(element, "AXSelectedTextMarkerRange")?;
    let text = text(
        parameterized(element, "AXStringForTextMarkerRange", &range)?,
        AX_DOCUMENT_PROOF_LIMIT,
    )?;
    let bounds = parameterized(element, "AXBoundsForTextMarkerRange", &range)
        .and_then(|value| bounds(&value));
    let mut selection = anchored(text, bounds, point, hit)?;
    selection.needs_clipboard = true;
    Some(selection)
}

enum Search {
    Selected(Selection),
    Protected,
    Missing,
}

fn selection_in_app(application: &CFType, point: NSPoint) -> Search {
    let started = Instant::now();
    let focused = element_attribute(application, "AXFocusedUIElement");
    if focused.as_deref().is_some_and(secure) {
        return Search::Protected;
    }
    let mut hit = copy_value(|out| unsafe {
        AXUIElementCopyElementAtPosition(application, point.x as f32, point.y as f32, out)
    })
    .and_then(prepare_element);
    let mut ancestors = Vec::new();
    while let Some(element) = hit {
        if started.elapsed() > AX_READ_BUDGET {
            return Search::Missing;
        }
        if secure(&element) {
            return Search::Protected;
        }
        let web_area = is_attribute(&element, "AXRole", "AXWebArea");
        hit = if web_area || ancestors.len() + 1 == MAX_ANCESTORS {
            None
        } else {
            element_attribute(&element, "AXParent")
        };
        ancestors.push((element, web_area));
    }

    let web_area = ancestors.last().filter(|(_, web_area)| *web_area);
    if let Some((document, _)) = web_area {
        if let Some(selection) = document_selection(document, point, true) {
            return Search::Selected(selection);
        }
    }

    for (element, _) in &ancestors {
        if started.elapsed() > AX_READ_BUDGET {
            return Search::Missing;
        }
        if let Some(selection) = standard_selection(element, point, true, web_area.is_some()) {
            return Search::Selected(selection);
        }
    }

    let Some(focused) = focused else {
        return Search::Missing;
    };
    if started.elapsed() > AX_READ_BUDGET {
        return Search::Missing;
    }
    let mut selection = standard_selection(&focused, point, false, web_area.is_some());

    // Some web views return a native wrapper from hit-testing. A marker
    // selection found through focus still needs bounds matching the gesture.
    if web_area.is_none() {
        let mut current = Some(focused);
        for _ in 0..MAX_ANCESTORS {
            let Some(element) = current else { break };
            if started.elapsed() > AX_READ_BUDGET || secure(&element) {
                break;
            }
            if is_attribute(&element, "AXRole", "AXWebArea") {
                if let Some(selection) = document_selection(&element, point, false) {
                    return Search::Selected(selection);
                }
                if let Some(selection) = &mut selection {
                    selection.needs_clipboard = true;
                }
                break;
            }
            current = element_attribute(&element, "AXParent");
        }
    }
    selection.map_or(Search::Missing, Search::Selected)
}

impl Reader {
    pub(super) fn lookup(&self, source: Source, point: NSPoint, allow_enable: bool) -> Lookup {
        if !trusted() {
            return Lookup::Unavailable;
        }
        let Some(application) = NonNull::new(unsafe { AXUIElementCreateApplication(source.pid) })
        else {
            return Lookup::Unavailable;
        };
        let application = unsafe { CFRetained::from_raw(application) };
        unsafe { AXUIElementSetMessagingTimeout(&application, 0.10) };
        match selection_in_app(&application, point) {
            Search::Selected(selection) => Lookup::Selected(selection),
            Search::Protected => Lookup::Unavailable,
            Search::Missing if allow_enable => self.enable_web_access(&application, source),
            Search::Missing => Lookup::Unavailable,
        }
    }

    fn enable_web_access(&self, application: &CFType, source: Source) -> Lookup {
        let Ok(mut enabled) = self.enabled.lock() else {
            return Lookup::Unavailable;
        };
        if let Some(when) = enabled.get(&source) {
            return WEB_READY_DELAY
                .checked_sub(when.elapsed())
                .map_or(Lookup::Unavailable, Lookup::Waiting);
        }

        // Electron's supported opt-in. Leave unsupported applications alone
        // and only try after a real selection gesture had no readable result.
        let manual = CFString::from_str("AXManualAccessibility");
        let mut settable = 0;
        if unsafe { AXUIElementIsAttributeSettable(application, &manual, &mut settable) } != 0
            || settable == 0
            || unsafe { AXUIElementSetAttributeValue(application, &manual, CFBoolean::new(true)) }
                != 0
        {
            return Lookup::Unavailable;
        }
        enabled.insert(source, Instant::now());
        Lookup::Waiting(WEB_READY_DELAY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_text_can_follow_the_pointer_when_marker_bounds_are_absent() {
        let pointer = NSPoint::new(250.0, 100.0);
        let message = "One message\nfrom two nodes";
        assert!(anchored(message.into(), None, pointer, false).is_none());
        let selection = anchored(message.into(), None, pointer, true).unwrap();
        assert_eq!(selection.text, message);
        assert!(selection.bounds.is_none());
    }

    #[test]
    fn document_bounds_reject_a_stale_selection_even_in_the_same_web_area() {
        let rect = NSRect::new(
            NSPoint::new(100.0, 100.0),
            objc2_foundation::NSSize::new(90.0, 18.0),
        );
        assert!(anchored("text".into(), Some(rect), NSPoint::new(210.0, 112.0), false).is_some());
        assert!(anchored("text".into(), Some(rect), NSPoint::new(210.0, 210.0), true).is_none());
    }
}
