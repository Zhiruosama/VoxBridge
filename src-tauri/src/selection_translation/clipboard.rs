//! Use the same selection serialization as the web app's Copy command.
use super::{accessibility, macos::frontmost_pid};
use objc2::{
    rc::{autoreleasepool, Retained},
    runtime::ProtocolObject,
};
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
use objc2_core_graphics::{CGEvent, CGEventFlags};
use objc2_foundation::NSArray;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};

static CLIPBOARD: Mutex<Option<isize>> = Mutex::new(None);
const MAX_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;
const COPY_TIMEOUT: Duration = Duration::from_millis(500);

pub(super) fn read_for_watcher(
    previous_sequence: Option<i64>,
    read: impl FnOnce() -> Result<String, String>,
) -> Option<super::ClipboardSample> {
    let mut ignored = CLIPBOARD.try_lock().ok()?;
    let board = NSPasteboard::generalPasteboard();
    if ignored.is_some() {
        let count = board.changeCount();
        if *ignored == Some(count) {
            return None;
        }
        *ignored = None;
    }
    super::sample_clipboard(
        previous_sequence,
        || Some(board.changeCount() as i64),
        || {
            board.types().is_none_or(|types| {
                types
                    .iter()
                    .any(|kind| &*kind == unsafe { NSPasteboardTypeString })
            })
        },
        read,
    )
}

type Item = Retained<ProtocolObject<dyn NSPasteboardWriting>>;

fn snapshot(board: &NSPasteboard) -> Option<Vec<Item>> {
    let mut remaining = MAX_SNAPSHOT_BYTES;
    let Some(items) = board.pasteboardItems() else {
        return board
            .types()
            .is_none_or(|types| types.is_empty())
            .then(Vec::new);
    };
    if items.len() > 64 {
        return None;
    }
    let mut saved = Vec::with_capacity(items.len());
    for item in items.iter() {
        let types = item.types();
        if types.is_empty() || types.len() > 64 {
            return None;
        }
        let copy = NSPasteboardItem::new();
        for kind in types.iter() {
            // Promised files have behavior that cannot be restored as bytes.
            if kind.to_string().contains("promise") {
                return None;
            }
            let data = item.dataForType(&kind)?;
            remaining = remaining.checked_sub(data.length())?;
            if !copy.setData_forType(&data, &kind) {
                return None;
            }
        }
        saved.push(ProtocolObject::from_retained(copy));
    }
    Some(saved)
}

pub(super) fn copy_selected(pid: i32, expected: &str, cancelled: &AtomicBool) -> Option<String> {
    autoreleasepool(|_| {
        let mut ignored = CLIPBOARD.lock().ok()?;
        let still_selected = || {
            !cancelled.load(Ordering::Acquire)
                && accessibility::trusted()
                && frontmost_pid() == Some(pid)
        };
        copy_transaction(
            &NSPasteboard::generalPasteboard(),
            expected,
            &mut ignored,
            || {
                if !still_selected() {
                    return None;
                }
                let down = CGEvent::new_keyboard_event(None, 8, true)?; // kVK_ANSI_C
                let up = CGEvent::new_keyboard_event(None, 8, false)?;
                for event in [&*down, &*up] {
                    CGEvent::set_flags(Some(event), CGEventFlags::MaskCommand);
                    CGEvent::post_to_pid(pid, Some(event));
                }
                Some(())
            },
            still_selected,
        )
    })
}

fn copy_transaction(
    board: &NSPasteboard,
    expected: &str,
    ignored: &mut Option<isize>,
    request_copy: impl FnOnce() -> Option<()>,
    still_selected: impl FnOnce() -> bool,
) -> Option<String> {
    let original_count = board.changeCount();
    let previous = snapshot(board)?;
    if board.changeCount() != original_count {
        return None;
    }
    request_copy()?;

    let started = Instant::now();
    while started.elapsed() < COPY_TIMEOUT {
        let count = board.changeCount();
        if count != original_count {
            if let Some(value) = board.stringForType(unsafe { NSPasteboardTypeString }) {
                if value.length() > accessibility::AX_DOCUMENT_PROOF_LIMIT * 2 {
                    *ignored = Some(count);
                    return None;
                }
                let copied = value.to_string();
                if board.changeCount() != count {
                    continue;
                }
                // An unrelated write that races this copy stays on the
                // clipboard. Skip it in the automatic watcher as well.
                if !matches_selection(expected, &copied) {
                    *ignored = Some(count);
                    return None;
                }
                if board.changeCount() != count {
                    return None;
                }
                board.clearContents();
                if !previous.is_empty()
                    && !board.writeObjects(&NSArray::from_retained_slice(&previous))
                {
                    return None;
                }
                let copied = copied.trim();
                return (still_selected()
                    && copied
                        .chars()
                        .take(crate::providers::TEXT_TRANSLATION_LIMIT + 1)
                        .count()
                        <= crate::providers::TEXT_TRANSLATION_LIMIT)
                    .then(|| copied.to_owned());
            }
        }
        thread::sleep(Duration::from_millis(12));
    }
    let count = board.changeCount();
    if count != original_count {
        *ignored = Some(count);
    }
    None
}

fn matches_selection(expected: &str, copied: &str) -> bool {
    let copied = copied.trim();
    if copied.is_empty() {
        return false;
    }
    if expected.trim() == copied {
        return true;
    }
    let mut expected = expected.chars().filter(|ch| ch.is_alphanumeric());
    let mut copied = copied.chars().filter(|ch| ch.is_alphanumeric());
    let Some(first) = copied.next() else {
        return false;
    };
    // Web AX strings can contain UI names between copied fragments. Match
    // both edges and all intervening alphanumerics in order.
    if expected.next() != Some(first) {
        return false;
    }
    let Some(last) = expected.next_back() else {
        return copied.next().is_none();
    };
    let Some(copied_last) = copied.next_back() else {
        return false;
    };
    last == copied_last && copied.all(|ch| expected.by_ref().any(|candidate| candidate == ch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_transaction_returns_clean_text_and_restores_rich_formats() {
        use objc2_foundation::{NSData, NSString};

        let board = NSPasteboard::pasteboardWithUniqueName();
        let plain = unsafe { NSPasteboardTypeString };
        let html = NSString::from_str("public.html");
        let item = NSPasteboardItem::new();
        assert!(item.setString_forType(&NSString::from_str("example"), plain));
        assert!(item.setData_forType(&NSData::with_bytes(b"<b>example</b>"), &html));
        let items = [ProtocolObject::from_retained(item)];
        assert!(board.writeObjects(&NSArray::from_retained_slice(&items)));

        let mut ignored = None;
        let selected = copy_transaction(
            &board,
            "first message Click to react 14:11 second message",
            &mut ignored,
            || {
                board.clearContents();
                board
                    .setString_forType(&NSString::from_str("first message\nsecond message"), plain)
                    .then_some(())
            },
            || true,
        );
        assert_eq!(selected.as_deref(), Some("first message\nsecond message"));
        assert!(ignored.is_none());
        assert_eq!(board.stringForType(plain).unwrap().to_string(), "example");
        assert_eq!(
            board.dataForType(&html).unwrap().to_vec(),
            b"<b>example</b>"
        );
    }

    #[test]
    fn a_different_clipboard_write_is_neither_sent_nor_overwritten() {
        use objc2_foundation::NSString;

        let board = NSPasteboard::pasteboardWithUniqueName();
        let plain = unsafe { NSPasteboardTypeString };
        assert!(board.setString_forType(&NSString::from_str("original"), plain));
        let mut ignored = None;
        let selected = copy_transaction(
            &board,
            "selected message",
            &mut ignored,
            || {
                board.clearContents();
                board
                    .setString_forType(&NSString::from_str("a different copy"), plain)
                    .then_some(())
            },
            || true,
        );
        assert!(selected.is_none());
        assert_eq!(ignored, Some(board.changeCount()));
        assert_eq!(
            board.stringForType(plain).unwrap().to_string(),
            "a different copy"
        );
    }

    #[test]
    fn copied_message_text_preserves_boundaries_and_discards_ax_controls() {
        let ax = "sent it in the edits channel:heart:Click to react Add Reaction Reply Forward More 14:11 Friday 14:11 probs cuz iim not tapped in <//3";
        let copied = "sent it in the edits channel\nprobs cuz iim not tapped in <//3";
        assert!(matches_selection(ax, copied));
        assert!(!matches_selection(ax, "unrelated clipboard data"));
        assert!(!matches_selection(ax, "channel\nprobs cuz iim not"));
    }

    #[test]
    fn proof_preserves_native_spacing_unicode_and_literal_punctuation() {
        assert!(matches_selection("你好   世界", "你好\n世界"));
        assert!(matches_selection("  <//3 ", "<//3"));
        assert!(matches_selection("🦋", "🦋"));
        assert!(!matches_selection("hello", "🦋"));
        assert!(!matches_selection("one thing", ""));
    }
}
