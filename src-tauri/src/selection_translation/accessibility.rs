use objc2_core_foundation::{CFGetTypeID, CFRetained, CFString, CFType};
use objc2_foundation::{NSPoint, NSRect};
use std::{
    ffi::c_void,
    ptr::NonNull,
    time::{Duration, Instant},
};

pub(super) struct Selection {
    pub(super) text: String,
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

fn secure(element: &CFType) -> bool {
    attribute(element, "AXSubrole")
        .and_then(|value| value.downcast::<CFString>().ok())
        .is_some_and(|subrole| subrole.to_string() == "AXSecureTextField")
}

fn bounds(element: &CFType) -> Option<NSRect> {
    let range = attribute(element, "AXSelectedTextRange")?;
    let value = copy_value(|out| unsafe {
        AXUIElementCopyParameterizedAttributeValue(
            element,
            &CFString::from_str("AXBoundsForRange"),
            &range,
            out,
        )
    })?;
    let mut rect = NSRect::default();
    // kAXValueCGRectType is 3 in AXValue.h.
    if CFGetTypeID(Some(&value)) != unsafe { AXValueGetTypeID() }
        || !unsafe { AXValueGetValue(&value, 3, (&mut rect as *mut NSRect).cast()) }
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

fn selection(element: &CFType, point: NSPoint, hit: bool) -> Option<Selection> {
    let value = attribute(element, "AXSelectedText")?
        .downcast::<CFString>()
        .ok()?;
    let max = crate::providers::TEXT_TRANSLATION_LIMIT;
    if value.length() > (max * 2) as isize {
        return None;
    }
    let text = value.to_string();
    let text = text.trim();
    if text.is_empty() || text.chars().take(max + 1).count() > max {
        return None;
    }
    let bounds = bounds(element);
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
    } else if !hit {
        // Avoid translating an old selection in a different focused control.
        return None;
    }
    Some(Selection {
        text: text.to_owned(),
        bounds,
    })
}

pub(super) fn read(pid: i32, point: NSPoint) -> Option<Selection> {
    if !trusted() {
        return None;
    }
    let application = NonNull::new(unsafe { AXUIElementCreateApplication(pid) })?;
    let application = unsafe { CFRetained::from_raw(application) };
    unsafe { AXUIElementSetMessagingTimeout(&application, 0.10) };
    let started = Instant::now();
    let focused = element_attribute(&application, "AXFocusedUIElement");
    if focused.as_deref().is_some_and(secure) {
        return None;
    }
    let mut hit = copy_value(|out| unsafe {
        AXUIElementCopyElementAtPosition(&application, point.x as f32, point.y as f32, out)
    })
    .and_then(prepare_element);
    let mut ancestors = Vec::new();
    while let Some(element) = hit {
        if started.elapsed() > Duration::from_millis(300) {
            return None;
        }
        if secure(&element) {
            return None;
        }
        hit = element_attribute(&element, "AXParent");
        ancestors.push(element);
        if ancestors.len() == 8 {
            break;
        }
    }
    for element in &ancestors {
        if started.elapsed() > Duration::from_millis(300) {
            return None;
        }
        if let Some(selection) = selection(element, point, true) {
            return Some(selection);
        }
    }
    let focused = focused?;
    if started.elapsed() > Duration::from_millis(300) {
        return None;
    }
    selection(&focused, point, false)
}
