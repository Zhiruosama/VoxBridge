mod monitor;
mod reader;

use super::Configuration;
use crate::providers;
use monitor::{Gesture, Monitor};
use serde::Deserialize;
use std::{sync::Mutex, time::Duration};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::{mpsc, oneshot, Semaphore};
use uuid::Uuid;
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::*,
};

type Sender = mpsc::UnboundedSender<Event>;
#[derive(Default)]
pub(crate) struct Controller {
    configure: tokio::sync::Mutex<()>,
    events: Mutex<Option<Sender>>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Action {
    Ready,
    Rendered { id: String, width: u32, height: u32 },
    Translate { id: String },
    Target { id: String, target: String },
    Copy { id: String, text: Option<String> },
    Close { id: String },
}

enum Event {
    Pointer(u32, POINT, u32),
    Foreground(usize),
    Selected(u64, Source, POINT, String),
    Verified(String, Option<String>),
    Finished(String, Result<String, String>),
    Action(Action),
    Dismiss,
    Stop(oneshot::Sender<()>),
}

pub(super) async fn configure(
    app: &AppHandle,
    config: Option<Configuration>,
) -> Result<(), String> {
    let controller = app.state::<Controller>();
    let _guard = controller.configure.lock().await;
    let previous = controller.events.lock().unwrap().take();
    if let Some(previous) = previous {
        let (tx, rx) = oneshot::channel();
        if previous.send(Event::Stop(tx)).is_ok() {
            let _ = rx.await;
        }
    }
    let Some(config) = config else { return Ok(()) };
    if !config.languages.iter().any(|l| l.value == config.target) {
        return Err("目标语言无效。".into());
    }
    let panel = match app.get_webview_window("selection") {
        Some(window) => window,
        None => WebviewWindowBuilder::new(
            app,
            "selection",
            tauri::WebviewUrl::App("index.html?window=selection".into()),
        )
        .title("VoxBridge")
        .inner_size(156., 56.)
        .visible(false)
        .focused(false)
        .always_on_top(true)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .build()
        .map_err(|e| e.to_string())?,
    };
    let hwnd = panel.hwnd().map_err(|e| e.to_string())?.0 as usize;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let monitor = Monitor::start(tx.clone()).await?;
    let mut runtime = Runtime {
        panel,
        hwnd,
        tx: tx.clone(),
        config,
        gesture: Gesture::default(),
        generation: 0,
        inspection: None,
        selection: None,
    };
    *controller.events.lock().unwrap() = Some(tx);
    tauri::async_runtime::spawn(async move {
        while let Some(event) = rx.recv().await {
            if let Event::Stop(done) = event {
                drop(monitor);
                runtime.dismiss();
                let _ = done.send(());
                return;
            }
            runtime.handle(event);
        }
    });
    Ok(())
}

fn send(app: &AppHandle, event: Event) {
    if let Some(tx) = app.state::<Controller>().events.lock().unwrap().as_ref() {
        let _ = tx.send(event);
    }
}

pub(crate) fn dismiss(app: &AppHandle) {
    send(app, Event::Dismiss);
}

pub(super) fn action(app: &AppHandle, value: serde_json::Value) -> Result<(), String> {
    send(
        app,
        Event::Action(serde_json::from_value(value).map_err(|e| e.to_string())?),
    );
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
struct Source {
    hwnd: usize,
    pid: u32,
}
impl Source {
    fn contains(self, point: POINT) -> bool {
        unsafe {
            let hwnd = GetAncestor(WindowFromPoint(point), GA_ROOT);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            hwnd.0 as usize == self.hwnd && pid == self.pid
        }
    }

    fn active_or_panel(self, panel: usize) -> bool {
        unsafe { GetForegroundWindow() }.0 as usize == panel || Self::current() == Some(self)
    }

    fn current() -> Option<Self> {
        unsafe {
            let hwnd = GetForegroundWindow();
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            (pid != 0 && pid != std::process::id()).then_some(Self {
                hwnd: hwnd.0 as usize,
                pid,
            })
        }
    }
}

// Share one permit across discovery and confirmation. Keep it in the blocking
// worker even if the UI stops waiting for an unresponsive accessibility provider.
async fn read_selection(source: Source, point: POINT) -> Option<String> {
    static READER: Semaphore = Semaphore::const_new(1);
    let permit = READER.acquire().await.ok()?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        if !source.contains(point) {
            return None;
        }
        reader::lookup(source.pid, point)
    })
    .await
    .ok()
    .flatten()
}

struct Runtime {
    panel: WebviewWindow,
    hwnd: usize,
    tx: Sender,
    config: Configuration,
    gesture: Gesture,
    generation: u64,
    inspection: Option<tauri::async_runtime::JoinHandle<()>>,
    selection: Option<Selection>,
}

struct Selection {
    source: Source,
    point: POINT,
    text: String,
    target: String,
    id: String,
    phase: Phase,
}

#[derive(serde::Serialize)]
#[serde(tag = "phase", content = "result", rename_all = "camelCase")]
enum Phase {
    Offer,
    Checking,
    SelectionFailed,
    Loading,
    Failed,
    Result(String),
}

impl Selection {
    fn confirmed(&self) -> bool {
        matches!(
            self.phase,
            Phase::Loading | Phase::Failed | Phase::Result(_)
        )
    }

    fn matches_verification(&self, id: &str, text: Option<&str>) -> Option<bool> {
        // A stale result must not reject a newer selection either.
        (self.id == id && matches!(self.phase, Phase::Checking))
            .then_some(text == Some(self.text.as_str()))
    }

    fn finish(&mut self, id: &str, result: Result<String, String>) -> bool {
        if self.id != id || !matches!(self.phase, Phase::Loading) {
            return false;
        }
        self.phase = match result {
            Ok(text) => Phase::Result(text),
            Err(_) => Phase::Failed,
        };
        true
    }
}

impl Runtime {
    fn dismiss(&mut self) {
        self.generation += 1;
        if let Some(task) = self.inspection.take() {
            task.abort();
        }
        if let Some(selection) = self.selection.take() {
            if matches!(selection.phase, Phase::Loading) {
                let _ = providers::cancel_translation(selection.id, self.panel.state());
            }
            // Pair the native non-activating show with a native hide. Tao's
            // initial hidden flag does not track visibility set by SetWindowPos.
            let hwnd = self.hwnd;
            let _ = self.panel.run_on_main_thread(move || unsafe {
                let _ = ShowWindow(HWND(hwnd as _), SW_HIDE);
            });
            let _ = self.panel.emit_to("selection", "selection-view", ());
        }
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Pointer(message, point, time) => {
                let root = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) }.0 as usize;
                if root == self.hwnd {
                    self.gesture = Gesture::default();
                    return;
                }
                if message != WM_LBUTTONUP {
                    self.dismiss();
                }
                if self.gesture.update(message, point, time) {
                    if let Some(source) = Source::current().filter(|s| s.hwnd == root) {
                        self.inspect(source, point);
                    }
                }
            }
            Event::Foreground(hwnd) => {
                if hwnd != self.hwnd
                    && self
                        .selection
                        .as_ref()
                        .is_none_or(|s| s.source.hwnd != hwnd)
                {
                    self.dismiss();
                }
            }
            Event::Selected(generation, source, point, text) => {
                if generation != self.generation || Source::current() != Some(source) {
                    return;
                }
                self.selection = Some(Selection {
                    source,
                    point,
                    text,
                    target: self.config.target.clone(),
                    id: Uuid::new_v4().to_string(),
                    phase: Phase::Offer,
                });
                self.publish();
            }
            Event::Verified(id, text) => {
                let Some(s) = self.selection.as_mut() else {
                    return;
                };
                let Some(matches) = s.matches_verification(&id, text.as_deref()) else {
                    return;
                };
                if !s.source.active_or_panel(self.hwnd) {
                    self.dismiss();
                } else if matches && s.source.contains(s.point) {
                    let target = s.target.clone();
                    self.translate(target);
                } else {
                    s.text.clear();
                    s.phase = Phase::SelectionFailed;
                    self.publish();
                }
            }
            Event::Finished(id, result) => {
                if self
                    .selection
                    .as_mut()
                    .is_some_and(|s| s.finish(&id, result))
                {
                    self.publish();
                }
            }
            Event::Action(action) => self.act(action),
            Event::Dismiss => self.dismiss(),
            Event::Stop(_) => unreachable!(),
        }
    }

    fn inspect(&mut self, source: Source, point: POINT) {
        let generation = self.generation;
        let tx = self.tx.clone();
        self.inspection = Some(tauri::async_runtime::spawn(async move {
            // Allow mouse-up to commit, then retry once for lazy document trees.
            for delay in [80, 550] {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                if Source::current() != Some(source) {
                    return;
                }
                if let Some(text) = read_selection(source, point).await {
                    let _ = tx.send(Event::Selected(generation, source, point, text));
                    return;
                }
            }
        }));
    }

    fn verify(&mut self) {
        let Some(s) = self.selection.as_mut() else {
            return;
        };
        s.phase = Phase::Checking;
        let (id, source, point) = (s.id.clone(), s.source, s.point);
        self.publish();
        let tx = self.tx.clone();
        self.inspection = Some(tauri::async_runtime::spawn(async move {
            // Keyboard edits and selection changes need not generate any mouse event.
            let text = tokio::time::timeout(Duration::from_secs(3), read_selection(source, point))
                .await
                .ok()
                .flatten();
            let _ = tx.send(Event::Verified(id, text));
        }));
    }

    fn publish(&self) {
        let Some(s) = &self.selection else { return };
        // Only display state crosses into the panel. No source text, profile or credentials.
        let view = serde_json::json!({
            "id": s.id, "content": s.phase, "target": s.target,
            "languages": self.config.languages, "labels": self.config.labels, "theme": self.config.theme,
            "opacity": self.config.opacity.clamp(0., 100.),
        });
        let _ = self.panel.emit_to("selection", "selection-view", view);
    }

    fn act(&mut self, action: Action) {
        let Some(s) = &self.selection else { return };
        if !s.source.active_or_panel(self.hwnd) {
            self.dismiss();
            return;
        }
        match action {
            Action::Ready => self.publish(),
            Action::Rendered { id, width, height } if id == s.id => self.show(s, width, height),
            Action::Close { id } if id == s.id => self.dismiss(),
            Action::Copy { id, text } if id == s.id => {
                if let Phase::Result(result) = &s.phase {
                    let text = text.as_ref().unwrap_or(result);
                    if text.is_empty() || !result.contains(text) {
                        return;
                    }
                    // Reuse the main window's copy path to suppress clipboard auto-translation.
                    let _ = self.panel.emit_to(
                        "main",
                        "text-overlay-request",
                        serde_json::json!({ "action": "copy", "text": text, "selectionId": s.id }),
                    );
                }
            }
            Action::Translate { id } if id == s.id && matches!(s.phase, Phase::Offer) => {
                self.verify();
            }
            Action::Translate { id } if id == s.id && matches!(s.phase, Phase::Failed) => {
                self.translate(s.target.clone());
            }
            Action::Target { id, target }
                if id == s.id
                    && s.confirmed()
                    && target != s.target
                    && self.config.languages.iter().any(|l| l.value == target) =>
            {
                self.translate(target);
            }
            _ => {}
        }
    }

    fn translate(&mut self, target: String) {
        let Some(s) = &mut self.selection else { return };
        if matches!(s.phase, Phase::Loading) {
            let _ = providers::cancel_translation(s.id.clone(), self.panel.state());
        }
        let id = Uuid::new_v4().to_string();
        s.id = id.clone();
        s.target = target.clone();
        s.phase = Phase::Loading;
        let text = s.text.clone();
        self.publish();
        let profile = self.config.profile.clone();
        let app = self.panel.app_handle().clone();
        let tx = self.tx.clone();
        tauri::async_runtime::spawn(async move {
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
            let _ = tx.send(Event::Finished(id, result));
        });
    }

    fn show(&self, s: &Selection, width: u32, height: u32) {
        let point = s.point;
        let Ok(Some(monitor)) = self
            .panel
            .monitor_from_point(point.x.into(), point.y.into())
        else {
            return;
        };
        let work = monitor.work_area();
        let (x, y, w, h) = placement(point, work, monitor.scale_factor(), width, height);
        let hwnd = self.hwnd;
        // Show without taking focus away from the selected document.
        let _ = self.panel.run_on_main_thread(move || unsafe {
            let _ = SetWindowPos(
                HWND(hwnd as _),
                Some(HWND_TOPMOST),
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        });
    }
}

fn placement(
    point: POINT,
    work: &tauri::PhysicalRect<i32, u32>,
    scale: f64,
    width: u32,
    height: u32,
) -> (i32, i32, i32, i32) {
    let px = |v: f64| (v * scale).round() as i32;
    let width = px(width.clamp(72, 480) as f64).min(work.size.width as i32);
    let height = px(height.clamp(40, 380) as f64).min(work.size.height as i32);
    let left = work.position.x;
    let top = work.position.y;
    let right = left + work.size.width as i32;
    let bottom = top + work.size.height as i32;
    let x = (point.x - width / 2).clamp(left, right - width);
    let below = point.y + px(16.);
    let y = if below + height <= bottom {
        below
    } else {
        point.y - height - px(20.)
    };
    (x, y.clamp(top, bottom - height), width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_translation_requires_the_current_offer_and_unchanged_selection() {
        let mut s = Selection {
            source: Source { hwnd: 1, pid: 2 },
            point: POINT::default(),
            text: "A".into(),
            target: "简体中文".into(),
            id: "current".into(),
            phase: Phase::Offer,
        };
        assert!(!s.confirmed());
        assert_eq!(s.matches_verification("current", Some("A")), None);
        s.phase = Phase::Checking;
        assert!(!s.confirmed());
        assert_eq!(s.matches_verification("old", Some("A")), None);
        assert_eq!(s.matches_verification("current", Some("B")), Some(false));
        assert_eq!(s.matches_verification("current", None), Some(false));
        assert_eq!(s.matches_verification("current", Some("A")), Some(true));
        s.phase = Phase::SelectionFailed;
        assert!(!s.confirmed());
        assert_eq!(s.matches_verification("current", Some("A")), None);
        for phase in [Phase::Loading, Phase::Failed, Phase::Result("ok".into())] {
            s.phase = phase;
            assert!(s.confirmed());
            assert_eq!(s.matches_verification("current", Some("A")), None);
        }
    }

    #[test]
    fn switching_targets_discards_stale_completions() {
        let mut s = Selection {
            source: Source { hwnd: 1, pid: 2 },
            point: POINT::default(),
            text: "Hello".into(),
            target: "简体中文".into(),
            id: "new".into(),
            phase: Phase::Loading,
        };
        assert!(!s.finish("old", Ok("old translation".into())));
        assert!(s.finish("new", Ok("你好".into())));
        assert!(!s.finish("new", Err("cancelled".into())));
        assert!(matches!(s.phase, Phase::Result(text) if text == "你好"));
    }

    #[test]
    fn places_both_views_inside_scaled_secondary_work_area() {
        let work = tauri::PhysicalRect {
            position: (-1920, -100).into(),
            size: (1920, 1040).into(),
        };
        for (width, height) in [(92, 48), (442, 254)] {
            for point in [POINT { x: -1919, y: -100 }, POINT { x: -1, y: 939 }] {
                let (x, y, w, h) = placement(point, &work, 1.5, width, height);
                assert!(x >= -1920 && x + w <= 0);
                assert!(y >= -100 && y + h <= 940);
                assert!(y > point.y || y + h < point.y);
                assert_eq!(w, width as i32 * 3 / 2);
            }
        }
    }
}
