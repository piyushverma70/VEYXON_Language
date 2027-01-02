//! Desktop UI (`use ui`), v1.4 MVP — tiny-app first.
//!
//! Beginner event-loop API, same shape as `web` (VEYXON has no
//! function values yet, so no callbacks):
//!
//! ```text
//! use ui
//! ui.window("Counter")
//! ui.label("count", "0")
//! ui.button("plus", "+1")
//! while true
//!     event = ui.next()
//!     if event == "close"
//!         ui.close()
//!     end
//! end
//! ```
//!
//! Widgets: `ui.label(id, text)`, `ui.button(id, text)`,
//! `ui.input(id, start_text)`. Read/update with `ui.get(id)` /
//! `ui.set(id, text)`. `ui.next()` blocks until a button is clicked
//! (returns its id) or the window is closed (returns "close").
//!
//! Tiny-app usool: egui immediate-mode rendering (the same engine as
//! the VEYXON installer), no browser engine, no Electron. The GUI
//! runs on its own thread; the interpreter thread only waits on
//! events, so an idle app does no work.
//!
//! Limits (honest): one window, vertical stack of widgets, no
//! images/layouts/themes yet, interpreter/VM only (native
//! `veyxon build` reports the std call as unsupported).

#[cfg(test)]
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

#[cfg(any(windows, target_os = "linux"))]
use eframe::egui;
use veyxon_diag::{Diagnostic, Span};
use veyxon_runtime::Value;

#[derive(Clone, PartialEq)]
enum WidgetKind {
    Label,
    Button,
    Input,
}

#[derive(Clone)]
struct Widget {
    id: String,
    kind: WidgetKind,
    text: String,
}

#[derive(Default)]
struct UiState {
    widgets: Vec<Widget>,
    closed: bool,
}

#[cfg(any(windows, target_os = "linux"))]
struct UiApp {
    state: Arc<Mutex<UiState>>,
    events: Sender<String>,
}

#[cfg(any(windows, target_os = "linux"))]
impl eframe::App for UiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if ui.ctx().input(|i| i.viewport().close_requested()) {
            let _ = self.events.send("close".to_string());
        }
        let mut clicked: Option<String> = None;
        {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                for w in state.widgets.iter_mut() {
                    match w.kind {
                        WidgetKind::Label => {
                            ui.label(&w.text);
                        }
                        WidgetKind::Button => {
                            if ui.button(&w.text).clicked() {
                                clicked = Some(w.id.clone());
                            }
                        }
                        WidgetKind::Input => {
                            ui.text_edit_singleline(&mut w.text);
                        }
                    }
                }
            });
        }
        if let Some(id) = clicked {
            let _ = self.events.send(id);
        }
        // Widgets can be added/changed from the interpreter thread at
        // any time; repaint at a gentle rate so changes show up
        // without busy-spinning.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
    }
}

struct Ui {
    state: Arc<Mutex<UiState>>,
    events: Receiver<String>,
}

static UI: Mutex<Option<Ui>> = Mutex::new(None);

fn err(file: &str, span: Span, msg: String, hint: &str) -> Diagnostic {
    Diagnostic::error("R032", file, span, msg, hint)
}

fn with_ui<T>(
    file: &str,
    span: Span,
    f: impl FnOnce(&mut Ui) -> Result<T, Diagnostic>,
) -> Result<T, Diagnostic> {
    let mut guard = UI.lock().unwrap();
    match guard.as_mut() {
        Some(ui) => f(ui),
        None => Err(err(
            file,
            span,
            "No window is open.".to_string(),
            "Call ui.window(\"My App\") first.",
        )),
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn window(file: &str, span: Span, _title: &str) -> Result<Value, Diagnostic> {
    Err(err(
        file,
        span,
        "Desktop UI is not available on this platform.".to_string(),
        "ui.window runs on Windows and Linux desktop for now.",
    ))
}

#[cfg(any(windows, target_os = "linux"))]
pub fn window(file: &str, span: Span, title: &str) -> Result<Value, Diagnostic> {
    let mut guard = UI.lock().unwrap();
    if guard.is_some() {
        return Err(err(
            file,
            span,
            "A window is already open.".to_string(),
            "VEYXON apps have one window for now; call ui.window once.",
        ));
    }
    let state = Arc::new(Mutex::new(UiState::default()));
    let (tx, rx) = channel::<String>();
    let app_state = state.clone();
    let title = title.to_string();
    let spawned = std::thread::Builder::new()
        .name("veyxon-ui".to_string())
        .spawn(move || {
            let mut options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_title(&title)
                    .with_inner_size([420.0, 320.0]),
                ..Default::default()
            };
            // The GUI runs on its own thread so the interpreter can
            // block on ui.next(); winit needs explicit permission.
            #[cfg(target_os = "linux")]
            {
                use winit::platform::wayland::EventLoopBuilderExtWayland;
                use winit::platform::x11::EventLoopBuilderExtX11;
                options.event_loop_builder = Some(Box::new(|builder| {
                    EventLoopBuilderExtX11::with_any_thread(builder, true);
                    EventLoopBuilderExtWayland::with_any_thread(builder, true);
                }));
            }
            #[cfg(windows)]
            {
                use winit::platform::windows::EventLoopBuilderExtWindows;
                options.event_loop_builder = Some(Box::new(|builder| {
                    EventLoopBuilderExtWindows::with_any_thread(builder, true);
                }));
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                eframe::run_native(
                    &title,
                    options,
                    Box::new(move |_cc| {
                        Ok(Box::new(UiApp {
                            state: app_state,
                            events: tx,
                        }))
                    }),
                )
            }));
            if result.is_err() {
                // No display / no OpenGL: tell the interpreter thread
                // through the same event channel instead of hanging.
                // (tx was moved into the app closure only on success;
                // on panic the channel closes and next() errors.)
            }
        });
    if let Err(e) = spawned {
        return Err(err(
            file,
            span,
            format!("Cannot start window thread: {}", e),
            "Check that a desktop session is available.",
        ));
    }
    *guard = Some(Ui { state, events: rx });
    Ok(Value::Unit)
}

fn add_widget(
    file: &str,
    span: Span,
    kind: WidgetKind,
    id: &str,
    text: &str,
) -> Result<Value, Diagnostic> {
    if id.trim().is_empty() {
        return Err(err(
            file,
            span,
            "Widget id must not be empty.".to_string(),
            "Give every widget a short id, for example ui.button(\"save\", \"Save\").",
        ));
    }
    with_ui(file, span, |ui| {
        let mut state = ui.state.lock().unwrap();
        if state.widgets.iter().any(|w| w.id == id) {
            return Err(err(
                file,
                span,
                format!("Widget id '{}' is already used.", id),
                "Use a different id for each widget.",
            ));
        }
        state.widgets.push(Widget {
            id: id.to_string(),
            kind,
            text: text.to_string(),
        });
        Ok(Value::Unit)
    })
}

pub fn label(file: &str, span: Span, id: &str, text: &str) -> Result<Value, Diagnostic> {
    add_widget(file, span, WidgetKind::Label, id, text)
}

pub fn button(file: &str, span: Span, id: &str, text: &str) -> Result<Value, Diagnostic> {
    add_widget(file, span, WidgetKind::Button, id, text)
}

pub fn input(file: &str, span: Span, id: &str, text: &str) -> Result<Value, Diagnostic> {
    add_widget(file, span, WidgetKind::Input, id, text)
}

pub fn get(file: &str, span: Span, id: &str) -> Result<Value, Diagnostic> {
    with_ui(file, span, |ui| {
        let state = ui.state.lock().unwrap();
        match state.widgets.iter().find(|w| w.id == id) {
            Some(w) => Ok(Value::String(w.text.clone())),
            None => Err(err(
                file,
                span,
                format!("No widget with id '{}'.", id),
                "Check the id spelling against ui.label/ui.input.",
            )),
        }
    })
}

pub fn set(file: &str, span: Span, id: &str, text: &str) -> Result<Value, Diagnostic> {
    with_ui(file, span, |ui| {
        let mut state = ui.state.lock().unwrap();
        match state.widgets.iter_mut().find(|w| w.id == id) {
            Some(w) => {
                w.text = text.to_string();
                Ok(Value::Unit)
            }
            None => Err(err(
                file,
                span,
                format!("No widget with id '{}'.", id),
                "Check the id spelling against ui.label/ui.input.",
            )),
        }
    })
}

/// Block until the user clicks a button (returns its id) or closes
/// the window (returns "close").
pub fn next(file: &str, span: Span) -> Result<Value, Diagnostic> {
    // Blocking here is safe: the GUI thread only takes the inner
    // state lock, never this global lock.
    let mut guard = UI.lock().unwrap();
    let Some(ui) = guard.as_mut() else {
        return Err(err(
            file,
            span,
            "No window is open.".to_string(),
            "Call ui.window(\"My App\") first.",
        ));
    };
    match ui.events.recv() {
        Ok(event) => Ok(Value::String(event)),
        Err(_) => Err(err(
            file,
            span,
            "Window closed unexpectedly (no display or graphics error).".to_string(),
            "Run on a desktop session with OpenGL available.",
        )),
    }
}

pub fn close(file: &str, span: Span) -> Result<Value, Diagnostic> {
    let mut guard = UI.lock().unwrap();
    match guard.take() {
        Some(ui) => {
            ui.state.lock().unwrap().closed = true;
            Ok(Value::Unit)
        }
        None => Err(err(
            file,
            span,
            "No window is open.".to_string(),
            "Call ui.window(\"My App\") first.",
        )),
    }
}

/// Widget snapshot for tests (id -> text), without opening a window.
#[cfg(test)]
fn snapshot(state: &UiState) -> BTreeMap<String, String> {
    state
        .widgets
        .iter()
        .map(|w| (w.id.clone(), w.text.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_holds_widgets_in_order() {
        let mut s = UiState::default();
        s.widgets.push(Widget {
            id: "count".into(),
            kind: WidgetKind::Label,
            text: "0".into(),
        });
        s.widgets.push(Widget {
            id: "plus".into(),
            kind: WidgetKind::Button,
            text: "+1".into(),
        });
        let snap = snapshot(&s);
        assert_eq!(snap["count"], "0");
        assert_eq!(s.widgets[1].id, "plus");
    }
}
