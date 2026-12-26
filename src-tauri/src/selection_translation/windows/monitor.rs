use super::{Event, Sender};
use std::cell::OnceCell;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
        Input::KeyboardAndMouse::GetDoubleClickTime,
        WindowsAndMessaging::*,
    },
};

thread_local! {
    static EVENTS: OnceCell<Sender> = const { OnceCell::new() };
}

fn send(event: Event) {
    EVENTS.with(|slot| {
        if let Some(events) = slot.get() {
            let _ = events.send(event);
        }
    });
}

// Callbacks run on the monitoring thread. Forward only button boundaries and
// scrolls; COM, rendering and network work never run inside a hook.
unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let message = w.0 as u32;
    if code == 0
        && matches!(
            message,
            WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_RBUTTONDOWN
                | WM_MBUTTONDOWN
                | WM_XBUTTONDOWN
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
        )
    {
        let mouse = &*(l.0 as *const MSLLHOOKSTRUCT);
        send(Event::Pointer(message, mouse.pt, mouse.time));
    }
    CallNextHookEx(None, code, w, l)
}

unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    send(Event::Foreground(hwnd.0 as usize));
}

pub(super) struct Monitor(u32);
impl Monitor {
    pub(super) async fn start(events: Sender) -> Result<Self, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("selection-mouse".into())
            .spawn(move || unsafe {
                let _ = EVENTS.with(|slot| slot.set(events));
                let mut msg = MSG::default();
                // Create the thread message queue before publishing the thread id.
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), None, 0) else {
                    return;
                };
                let focus = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    None,
                    Some(foreground),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                );
                if !focus.is_invalid() {
                    if tx.send(Self(GetCurrentThreadId())).is_ok() {
                        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                            DispatchMessageW(&msg);
                        }
                    }
                    let _ = UnhookWinEvent(focus);
                }
                let _ = UnhookWindowsHookEx(hook);
            })
            .map_err(|e| e.to_string())?;
        rx.await.map_err(|_| "无法启动划词监听。".into())
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

#[derive(Default)]
pub(super) struct Gesture {
    down: Option<POINT>,
    last: Option<(POINT, u32)>,
}

fn moved(a: POINT, b: POINT) -> bool {
    a.x.abs_diff(b.x) >= 4 || a.y.abs_diff(b.y) >= 4
}

impl Gesture {
    pub(super) fn update(&mut self, message: u32, point: POINT, time: u32) -> bool {
        match message {
            WM_LBUTTONDOWN => self.down = Some(point),
            WM_LBUTTONUP => {
                let Some(start) = self.down.take() else {
                    return false;
                };
                let drag = moved(start, point);
                let double = self.last.is_some_and(|(previous, then)| {
                    !moved(previous, point)
                        && time.wrapping_sub(then) <= unsafe { GetDoubleClickTime() }
                });
                self.last = (!drag).then_some((point, time));
                return drag || double;
            }
            _ => *self = Self::default(),
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_drag_or_double_click_and_resets_on_scroll() {
        let p = POINT { x: 30, y: 40 };
        let q = POINT { x: 50, y: 40 };
        let mut g = Gesture::default();
        assert!(!g.update(WM_LBUTTONUP, p, 1));
        assert!(!g.update(WM_LBUTTONDOWN, p, 10));
        assert!(!g.update(WM_LBUTTONUP, p, 20));
        g.update(WM_LBUTTONDOWN, p, 30);
        assert!(g.update(WM_LBUTTONUP, p, 40));
        g.update(WM_LBUTTONDOWN, p, 50);
        g.update(WM_MOUSEWHEEL, p, 55);
        assert!(!g.update(WM_LBUTTONUP, q, 60));
        g.update(WM_LBUTTONDOWN, p, 70);
        assert!(g.update(WM_LBUTTONUP, q, 80));
    }
}
