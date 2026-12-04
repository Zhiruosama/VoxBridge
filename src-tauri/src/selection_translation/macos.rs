use super::{
    accessibility::{self, Lookup},
    clipboard,
    panel::{contains, Anchor, Content, Panel},
    Configuration,
};
use crate::{providers, text_overlay::TextAction};
use block2::RcBlock;
use objc2::{
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    MainThreadMarker,
};
use objc2_app_kit::{
    NSEvent, NSEventMask, NSEventType, NSScreen, NSWorkspace,
    NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::{
    NSNotification, NSObjectProtocol, NSOperationQueue, NSPoint, NSRect, NSString, NSURL,
};
use std::{
    cell::RefCell,
    ptr::NonNull,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;

thread_local! {
    // AppKit delivers the monitors and button actions on the main thread.
    static STATE: RefCell<State> = RefCell::new(State::default());
}

#[derive(Default)]
struct State {
    generation: u64,
    dragged: bool,
    inspection: Option<tauri::async_runtime::JoinHandle<()>>,
    runtime: Option<Runtime>,
}

impl State {
    fn invalidate_selection(&mut self) {
        self.generation += 1;
        self.dragged = false;
        if let Some(task) = self.inspection.take() {
            task.abort();
        }
        if let Some(runtime) = &mut self.runtime {
            runtime.hide();
        }
    }
}

struct Runtime {
    app: AppHandle,
    configuration: Configuration,
    monitors: Monitors,
    reader: Arc<accessibility::Reader>,
    panel: Option<Panel>,
    selection: Option<ActiveSelection>,
}

struct ActiveSelection {
    anchor: Anchor,
    pid: i32,
    text: String,
    needs_clipboard: bool,
    cancelled: Arc<AtomicBool>,
    target: usize,
    phase: Phase,
}

enum Phase {
    Offer,
    Acquiring(String),
    Loading(String),
    SelectionFailed,
    Failed,
    Result(String),
}

impl Phase {
    fn finish(&mut self, id: &str, result: Result<String, String>) -> bool {
        if !matches!(self, Self::Loading(current) if current == id) {
            return false;
        }
        *self = match result {
            Ok(text) => Self::Result(text),
            Err(_) => Self::Failed,
        };
        true
    }
}

impl Runtime {
    fn show(&mut self, mtm: MainThreadMarker) {
        let Some(selection) = self.selection.as_ref() else {
            return;
        };
        let content = match &selection.phase {
            Phase::Offer => Content::Offer,
            Phase::Acquiring(_) => Content::Acquiring,
            Phase::Loading(_) => Content::Loading,
            Phase::SelectionFailed => Content::SelectionFailed,
            Phase::Failed => Content::Failed,
            Phase::Result(text) => Content::Result(text),
        };
        self.panel.get_or_insert_with(|| Panel::new(mtm)).show(
            selection.anchor,
            &self.configuration,
            selection.target,
            content,
        );
    }

    fn hide(&mut self) {
        if let Some(selection) = self.selection.take() {
            selection.cancelled.store(true, Ordering::Release);
            if let Phase::Loading(id) = selection.phase {
                let _ = providers::cancel_translation(id, self.app.state());
            }
        }
        if let Some(panel) = &self.panel {
            panel.hide();
        }
    }
}

struct Monitors {
    global: Retained<AnyObject>,
    local: Retained<AnyObject>,
    workspace: [Retained<ProtocolObject<dyn NSObjectProtocol>>; 2],
}

impl Monitors {
    fn install() -> Result<Self, String> {
        let global =
            RcBlock::new(|event: NonNull<NSEvent>| on_global_event(unsafe { event.as_ref() }));
        let global = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
            NSEventMask::LeftMouseDown
                | NSEventMask::LeftMouseDragged
                | NSEventMask::LeftMouseUp
                | NSEventMask::RightMouseDown
                | NSEventMask::OtherMouseDown
                | NSEventMask::ScrollWheel,
            &global,
        )
        .ok_or("无法启动划词监听。")?;
        let local = RcBlock::new(|event: NonNull<NSEvent>| {
            let position = NSEvent::mouseLocation();
            let inside = STATE.with_borrow(|state| {
                state
                    .runtime
                    .as_ref()
                    .and_then(|runtime| runtime.panel.as_ref())
                    .is_some_and(|panel| panel.contains(position))
            });
            if !inside {
                dismiss();
            }
            event.as_ptr()
        });
        let local = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::LeftMouseDown
                    | NSEventMask::RightMouseDown
                    | NSEventMask::OtherMouseDown,
                &local,
            )
        };
        let Some(local) = local else {
            unsafe { NSEvent::removeMonitor(&global) };
            return Err("无法启动划词监听。".into());
        };
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        let queue = NSOperationQueue::mainQueue();
        let changed = RcBlock::new(|_: NonNull<NSNotification>| dismiss());
        let workspace = unsafe {
            [
                NSWorkspaceDidActivateApplicationNotification,
                NSWorkspaceActiveSpaceDidChangeNotification,
            ]
            .map(|name| {
                center.addObserverForName_object_queue_usingBlock(
                    Some(name),
                    None,
                    Some(&queue),
                    &changed,
                )
            })
        };
        Ok(Self {
            global,
            local,
            workspace,
        })
    }

    fn remove(self) {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        unsafe {
            NSEvent::removeMonitor(&self.global);
            NSEvent::removeMonitor(&self.local);
            for observer in self.workspace {
                center.removeObserver(observer.as_ref());
            }
        }
    }
}

pub(super) fn configure(
    app: AppHandle,
    configuration: Option<Configuration>,
) -> Result<(), String> {
    STATE.with_borrow_mut(|state| {
        state.invalidate_selection();
        if let Some(configuration) = configuration {
            if let Some(runtime) = &mut state.runtime {
                runtime.configuration = configuration;
            } else {
                state.runtime = Some(Runtime {
                    app,
                    configuration,
                    monitors: Monitors::install()?,
                    reader: Arc::default(),
                    panel: None,
                    selection: None,
                });
            }
        } else if let Some(runtime) = state.runtime.take() {
            runtime.monitors.remove();
        }
        Ok(())
    })
}

pub(super) fn access(open_settings: bool) -> Result<bool, String> {
    let trusted = accessibility::trusted();
    if open_settings && !trusted {
        let url = NSURL::URLWithString(&NSString::from_str(
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
        ))
        .ok_or("无法打开辅助功能设置。")?;
        if !NSWorkspace::sharedWorkspace().openURL(&url) {
            return Err("无法打开辅助功能设置。".into());
        }
    }
    Ok(trusted)
}

pub(super) fn dismiss() {
    STATE.with_borrow_mut(State::invalidate_selection);
}

pub(super) fn frontmost_pid() -> Option<i32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|app| app.processIdentifier())
}

fn on_global_event(event: &NSEvent) {
    match event.r#type() {
        NSEventType::LeftMouseDragged => STATE.with_borrow_mut(|state| state.dragged = true),
        NSEventType::LeftMouseUp => {
            let dragged = STATE.with_borrow_mut(|state| std::mem::take(&mut state.dragged));
            if (dragged || event.clickCount() > 1) && accessibility::trusted() {
                inspect_selection();
            }
        }
        // Includes scroll and clicks in the source app, to avoid a detached card.
        _ => dismiss(),
    }
}

fn inspect_selection() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(application) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
        return;
    };
    let pid = application.processIdentifier();
    if pid as u32 == std::process::id() {
        return;
    }
    let source = accessibility::Source {
        pid,
        launch_date: application
            .launchDate()
            .map(|date| date.timeIntervalSince1970().to_bits()),
    };
    let pointer = NSEvent::mouseLocation();
    let screens = NSScreen::screens(mtm);
    let Some(primary) = screens.firstObject() else {
        return;
    };
    let primary = primary.frame();
    let desktop_top = primary.origin.y + primary.size.height;
    let Some(screen) = screens
        .iter()
        .find(|screen| contains(screen.frame(), pointer))
    else {
        return;
    };
    let screen = screen.visibleFrame();
    let point = NSPoint::new(pointer.x, desktop_top - pointer.y);
    let Some((app, reader, generation)) = STATE.with_borrow(|state| {
        state.runtime.as_ref().map(|runtime| {
            (
                runtime.app.clone(),
                Arc::clone(&runtime.reader),
                state.generation,
            )
        })
    }) else {
        return;
    };

    let inspection = tauri::async_runtime::spawn(async move {
        // Mouse-up is observed before some apps finish updating their AX selection.
        tokio::time::sleep(Duration::from_millis(75)).await;
        let first_reader = Arc::clone(&reader);
        let first =
            tauri::async_runtime::spawn_blocking(move || first_reader.lookup(source, point, true))
                .await;
        let selection = match first {
            Ok(Lookup::Selected(selection)) => selection,
            Ok(Lookup::Waiting(delay)) => {
                // Electron enables the document tree asynchronously. A new
                // selection cancels this timer through the existing generation.
                tokio::time::sleep(delay).await;
                let retry = tauri::async_runtime::spawn_blocking(move || {
                    reader.lookup(source, point, false)
                })
                .await;
                let Ok(Lookup::Selected(selection)) = retry else {
                    return;
                };
                selection
            }
            _ => return,
        };
        let bounds = selection.bounds.map(|rect| {
            NSRect::new(
                NSPoint::new(
                    rect.origin.x,
                    desktop_top - rect.origin.y - rect.size.height,
                ),
                rect.size,
            )
        });
        let _ = app.run_on_main_thread(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            if frontmost_pid() != Some(pid) || !accessibility::trusted() {
                return;
            }
            STATE.with_borrow_mut(|state| {
                if state.generation != generation {
                    return;
                }
                state.inspection = None;
                if let Some(runtime) = &mut state.runtime {
                    runtime.selection = Some(ActiveSelection {
                        anchor: Anchor {
                            pointer,
                            selection: bounds,
                            screen,
                        },
                        pid,
                        text: selection.text,
                        needs_clipboard: selection.needs_clipboard,
                        cancelled: Arc::default(),
                        target: runtime
                            .configuration
                            .languages
                            .iter()
                            .position(|language| language.value == runtime.configuration.target)
                            .unwrap_or_default(),
                        phase: Phase::Offer,
                    });
                    runtime.show(mtm);
                }
            });
        });
    });
    STATE.with_borrow_mut(|state| state.inspection = Some(inspection));
}

pub(super) fn translate() {
    request_translation(None);
}

pub(super) fn select_target(index: usize) {
    request_translation(Some(index));
}

fn request_translation(change_target: Option<usize>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if !accessibility::trusted() {
        dismiss();
        return;
    }
    let Some((app, profile, target, text, clipboard_copy, id, generation)) =
        STATE.with_borrow_mut(|state| {
            let runtime = state.runtime.as_mut()?;
            let selection = runtime.selection.as_mut()?;
            if frontmost_pid() != Some(selection.pid) {
                return None;
            }
            let index = match change_target {
                Some(index)
                    if index != selection.target
                        && !matches!(selection.phase, Phase::Offer | Phase::Acquiring(_)) =>
                {
                    index
                }
                None if matches!(
                    selection.phase,
                    Phase::Offer | Phase::Failed | Phase::SelectionFailed
                ) =>
                {
                    selection.target
                }
                _ => return None,
            };
            let target = runtime.configuration.languages.get(index)?.value.clone();
            if let Phase::Loading(previous) = &selection.phase {
                let _ = providers::cancel_translation(previous.clone(), runtime.app.state());
            }
            let id = Uuid::new_v4().to_string();
            selection.target = index;
            let clipboard_copy = selection
                .needs_clipboard
                .then(|| (selection.pid, Arc::clone(&selection.cancelled)));
            selection.phase = if clipboard_copy.is_some() {
                Phase::Acquiring(id.clone())
            } else {
                Phase::Loading(id.clone())
            };
            let text = selection.text.clone();
            runtime.show(mtm);
            Some((
                runtime.app.clone(),
                runtime.configuration.profile.clone(),
                target,
                text,
                clipboard_copy,
                id,
                state.generation,
            ))
        })
    else {
        return;
    };

    tauri::async_runtime::spawn(async move {
        let text = match clipboard_copy {
            Some((pid, cancelled)) => {
                let copied = tauri::async_runtime::spawn_blocking(move || {
                    clipboard::copy_selected(pid, &text, &cancelled)
                })
                .await
                .ok()
                .flatten();
                let (tx, rx) = tokio::sync::oneshot::channel();
                let copy_id = id.clone();
                if app
                    .run_on_main_thread(move || {
                        let input = accept_copied_selection(generation, &copy_id, copied);
                        let _ = tx.send(input);
                    })
                    .is_err()
                {
                    return;
                }
                let Ok(Some(text)) = rx.await else { return };
                text
            }
            None => text,
        };
        let result = providers::translate(
            profile,
            text,
            "自动识别".into(),
            target,
            id.clone(),
            None,
            None,
            Some(true),
            app.state(),
        )
        .await;
        let _ = app.run_on_main_thread(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            if !accessibility::trusted() {
                dismiss();
                return;
            }
            STATE.with_borrow_mut(|state| {
                if state.generation != generation {
                    return;
                }
                if let Some(runtime) = &mut state.runtime {
                    if let Some(selection) = &mut runtime.selection {
                        if selection.phase.finish(&id, result) {
                            runtime.show(mtm);
                        }
                    }
                }
            });
        });
    });
}

fn accept_copied_selection(generation: u64, id: &str, copied: Option<String>) -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    STATE.with_borrow_mut(|state| {
        if state.generation != generation {
            return None;
        }
        let runtime = state.runtime.as_mut()?;
        let selection = runtime.selection.as_mut()?;
        if !matches!(&selection.phase, Phase::Acquiring(current) if current == id) {
            return None;
        }
        let copied =
            copied.filter(|_| accessibility::trusted() && frontmost_pid() == Some(selection.pid));
        if let Some(text) = &copied {
            selection.text.clone_from(text);
            selection.needs_clipboard = false;
            selection.phase = Phase::Loading(id.into());
        } else {
            selection.phase = Phase::SelectionFailed;
        }
        runtime.show(mtm);
        copied
    })
}

pub(super) fn copy_translation() {
    STATE.with_borrow(|state| {
        let Some(runtime) = &state.runtime else {
            return;
        };
        if let Some(ActiveSelection {
            phase: Phase::Result(text),
            ..
        }) = &runtime.selection
        {
            // Route through the existing copy path so the clipboard watcher ignores this write.
            let _ = runtime.app.emit_to(
                "main",
                "text-overlay-request",
                TextAction::Copy { text: text.clone() },
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_a_cancelled_language_request_after_switching_targets() {
        let mut phase = Phase::Loading("current".into());
        assert!(!phase.finish("previous", Ok("Old translation".into())));
        assert!(matches!(phase, Phase::Loading(_)));
        assert!(phase.finish("current", Ok("New translation".into())));
        assert!(!phase.finish("previous", Err("Cancelled".into())));
        assert!(matches!(phase, Phase::Result(text) if text == "New translation"));
    }
}
