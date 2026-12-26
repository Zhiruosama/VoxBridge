//! UI Automation must run off the UI and mouse hook threads. Never synthesize
//! Ctrl+C or use a control's name/value as a substitute for a text selection.
use crate::providers::TEXT_TRANSLATION_LIMIT;
use windows::Win32::{
    Foundation::POINT,
    System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED, SAFEARRAY,
        },
        Ole::{
            SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElemsize,
            SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
        },
    },
    UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, IUIAutomationTextPattern, UIA_TextPatternId,
    },
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub(super) fn lookup(pid: u32, point: POINT) -> Option<String> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _com = Apartment;
        let automation: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        automation.SetConnectionTimeout(500).ok()?;
        automation.SetTransactionTimeout(500).ok()?;
        let mut element = automation.ElementFromPoint(point).ok()?;
        let walker = automation.RawViewWalker().ok()?;
        // Chromium may hit-test a static text leaf inside the document.
        for _ in 0..24 {
            if element.CurrentProcessId().ok()? as u32 != pid
                || element.CurrentIsPassword().ok()?.as_bool()
            {
                return None;
            }
            if let Ok(pattern) =
                element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            {
                let ranges = pattern.GetSelection().ok()?;
                if ranges.Length().ok()? != 1 {
                    return None;
                }
                let range = ranges.GetElement(0).ok()?;
                if !Rectangles(range.GetBoundingRectangles().ok()?).near(point)? {
                    return None;
                }
                // GetText counts UTF-16 units. Leave a sentinel beyond even a
                // selection made entirely of surrogate pairs to detect truncation.
                let raw = range
                    .GetText((TEXT_TRANSLATION_LIMIT * 2 + 1) as i32)
                    .ok()?;
                return selected(String::from_utf16(&raw).ok()?);
            }
            element = walker.GetParentElement(&element).ok()?;
        }
        None
    }
}

fn selected(text: String) -> Option<String> {
    if text.contains(['\0', '\u{fffc}']) || text.chars().count() > TEXT_TRANSLATION_LIMIT {
        return None;
    }
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

// UIA transfers ownership of a one-dimensional array of doubles (x, y, w, h).
struct Rectangles(*mut SAFEARRAY);
impl Drop for Rectangles {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = SafeArrayDestroy(self.0);
            }
        }
    }
}
impl Rectangles {
    fn near(&self, point: POINT) -> Option<bool> {
        unsafe {
            let array = self.0;
            if array.is_null() || SafeArrayGetDim(array) != 1 || SafeArrayGetElemsize(array) != 8 {
                return None;
            }
            let count = SafeArrayGetUBound(array, 1)
                .ok()?
                .checked_sub(SafeArrayGetLBound(array, 1).ok()?)?
                .checked_add(1)?;
            if count <= 0 || count % 4 != 0 || count as usize > TEXT_TRANSLATION_LIMIT * 4 {
                return None;
            }
            let mut data = std::ptr::null_mut();
            SafeArrayAccessData(array, &mut data).ok()?;
            let found = !data.is_null()
                && std::slice::from_raw_parts(data.cast::<f64>(), count as usize)
                    .chunks_exact(4)
                    .any(|r| near_line(r, point));
            SafeArrayUnaccessData(array).ok()?;
            Some(found)
        }
    }
}

fn near_line(r: &[f64], point: POINT) -> bool {
    let (x, y) = (point.x as f64, point.y as f64);
    let gap = 32.0;
    r.iter().all(|v| v.is_finite())
        && r[2] > 0.0
        && r[3] > 0.0
        && x >= r[0] - gap
        && x <= r[0] + r[2] + gap
        && y >= r[1] - gap
        && y <= r[1] + r[3] + gap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows desktop for UI Automation hit testing"]
    fn reads_only_the_selected_range_in_a_native_editor() {
        use windows::{
            core::w,
            Win32::{
                Foundation::{HWND, LPARAM, WPARAM},
                UI::WindowsAndMessaging::*,
            },
        };
        // No simulated input or clipboard access. The UI thread must keep
        // pumping messages while the MTA worker queries these test controls.
        unsafe {
            let host = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("VoxBridge selection test"),
                WS_POPUP,
                80,
                80,
                360,
                80,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            const EM_SETSEL: u32 = 0x00b1;
            let mut editor = 0usize;
            for (y, style) in [(0, 0), (40, ES_PASSWORD)] {
                let edit = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("EDIT"),
                    w!("Selected unrelated text"),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE((style | ES_NOHIDESEL) as u32),
                    0,
                    y,
                    360,
                    32,
                    Some(host),
                    None,
                    None,
                    None,
                )
                .unwrap();
                if style == 0 {
                    editor = edit.0 as usize;
                }
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(8)));
            }
            let _ = ShowWindow(host, SW_SHOWNOACTIVATE);
            let worker = std::thread::spawn(move || {
                let pid = std::process::id();
                let point = POINT { x: 100, y: 90 };
                let original = lookup(pid, point);
                // Change and clear the selection without a mouse or foreground event.
                let reread = |end| {
                    SendMessageW(
                        HWND(editor as _),
                        EM_SETSEL,
                        Some(WPARAM(0)),
                        Some(LPARAM(end)),
                    );
                    lookup(pid, point)
                };
                (
                    original,
                    reread(5),
                    reread(0),
                    lookup(pid, POINT { x: 100, y: 130 }),
                    lookup(pid + 1, point),
                )
            });
            let start = std::time::Instant::now();
            let mut msg = MSG::default();
            while !worker.is_finished() && start.elapsed().as_secs() < 8 {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            DestroyWindow(host).unwrap();
            assert!(worker.is_finished());
            assert_eq!(
                worker.join().unwrap(),
                (
                    Some("Selected".into()),
                    Some("Selec".into()),
                    None,
                    None,
                    None
                )
            );
        }
    }

    #[test]
    fn rejects_empty_embedded_objects_and_truncated_selections() {
        assert_eq!(
            selected("  中文\r\nhello  ".into()).as_deref(),
            Some("中文\r\nhello")
        );
        for invalid in [" ", "\n", "foo\0bar", "foo\u{fffc}"] {
            assert!(selected(invalid.into()).is_none());
        }
        assert!(selected("🌍".repeat(10_000)).is_some());
        assert!(selected("🌍".repeat(10_001)).is_none());
        assert!(selected(" ".repeat(10_000) + "a").is_none());
    }
    #[test]
    fn matches_a_visible_line_not_a_distant_selection() {
        let p = POINT { x: -120, y: 10 };
        assert!(near_line(&[-300., 0., 165., 20.], p));
        assert!(!near_line(&[-300., 80., 165., 20.], p));
        assert!(!near_line(&[-120., 0., 0., 20.], p));
        assert!(!near_line(&[-300., 0., f64::INFINITY, 20.], p));
    }
}
