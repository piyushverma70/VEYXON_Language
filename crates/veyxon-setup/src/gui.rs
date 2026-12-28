//! Graphical installer (egui/eframe), 5-step flow per VEYXON_INSTALLER_GUI_SPEC.md.
//!
//! Design follows established language installers: Python's single clear
//! primary action and plain type hierarchy, VS Code / Inno Setup's
//! right-aligned Back / Next / Cancel footer, one job per screen.
//!
//! Threading rule: the UI thread never blocks. Editor discovery and the
//! install itself run on worker threads and report back over channels;
//! the window stays responsive (spinner + animated progress) throughout.
//!
//! Privacy (DPDP): this installer collects no personal data, sends no
//! telemetry, and makes no network calls. Everything happens on this PC.

use crate::detect::{detect_existing_install, is_upgrade, ExistingChoice, ExistingInstall};
use crate::editors::{discover_editors, DetectedEditor};
use crate::{
    default_install_dir, execute_install, per_machine_install_dir, per_user_install_dir,
    InstallSummary, SetupAction, SetupOptions, IS_STUB, VERSION_STR,
};
use eframe::egui;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

// ---- Design tokens -------------------------------------------------------
const BG: egui::Color32 = egui::Color32::from_rgb(0x0B, 0x12, 0x26);
const RAIL: egui::Color32 = egui::Color32::from_rgb(0x0E, 0x17, 0x30);
const CARD: egui::Color32 = egui::Color32::from_rgb(0x13, 0x1E, 0x3D);
const CARD_HOVER: egui::Color32 = egui::Color32::from_rgb(0x18, 0x26, 0x4C);
const BORDER: egui::Color32 = egui::Color32::from_rgb(0x2A, 0x3A, 0x5F);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(0x7C, 0x3A, 0xED);
const TEXT: egui::Color32 = egui::Color32::from_rgb(0xF1, 0xF5, 0xF9);
const MUTED: egui::Color32 = egui::Color32::from_rgb(0x94, 0xA3, 0xB8);
const ERROR: egui::Color32 = egui::Color32::from_rgb(0xF8, 0x71, 0x71);
const WARN: egui::Color32 = egui::Color32::from_rgb(0xFB, 0xBF, 0x24);
const SUCCESS: egui::Color32 = egui::Color32::from_rgb(0x34, 0xD3, 0x99);
const SUCCESS_FILL: egui::Color32 = egui::Color32::from_rgb(0x16, 0xA3, 0x4A);

const MARK_SVG: &[u8] = include_bytes!("../../../assets/brand/veyxon-mark.svg");
/// Real VEYXON logo as raw 64x64 RGBA for the window/titlebar icon,
/// so Windows does not show its default hexagon placeholder.
const ICON_RGBA: &[u8] = include!("icon_data.rs");
const STEPS: [&str; 5] = ["Welcome", "Options", "Editors", "Install", "Finish"];
const BTN: egui::Vec2 = egui::vec2(118.0, 36.0);

// ---- Layout budget (fixed 820x540 window) --------------------------------
// The Options step must fit the central viewport without scrolling:
// at the previous spacing the "Create Start Menu shortcut" checkbox
// was clipped at the bottom edge (physical-PC audit, 2026-12-28).
// These constants are the single source for that page's vertical
// spacing; `options_page_fits_viewport` guards the budget.
const WINDOW_H: f32 = 540.0;
const NAV_MARGIN_Y: f32 = 14.0; // bottom nav panel inner margin
const CENTRAL_MARGIN_Y: f32 = 24.0; // central panel inner margin
const OPT_SPACE_AFTER_SUBTITLE: f32 = 12.0;
const OPT_SPACE_BETWEEN_CARDS: f32 = 8.0;
const OPT_SPACE_AFTER_CARDS: f32 = 14.0;
const OPT_SPACE_BEFORE_CHECKBOXES: f32 = 12.0;
const OPT_SPACE_AFTER_CHECKBOXES: f32 = 10.0; // bottom breathing room
const OPT_CARD_MARGIN_Y: i8 = 11; // option_card inner margin (vertical)

#[derive(Clone, Copy, PartialEq, Eq)]
enum StepState {
    Done,
    Current,
    Upcoming,
}

/// Round step marker: a green circle with a white tick once the step is
/// complete, an accent ring with a dot for the current step, and a muted
/// ring for steps still to come. Drawn, not a font glyph, so it renders
/// identically on every Windows font setup.
fn step_badge(ui: &mut egui::Ui, state: StepState, diameter: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(diameter, diameter), egui::Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    match state {
        StepState::Done => {
            painter.circle_filled(center, diameter * 0.45, SUCCESS_FILL);
            let tick = egui::Stroke::new(diameter * 0.11, egui::Color32::WHITE);
            painter.line_segment(
                [
                    center + egui::vec2(-0.20 * diameter, 0.02 * diameter),
                    center + egui::vec2(-0.06 * diameter, 0.17 * diameter),
                ],
                tick,
            );
            painter.line_segment(
                [
                    center + egui::vec2(-0.06 * diameter, 0.17 * diameter),
                    center + egui::vec2(0.22 * diameter, -0.16 * diameter),
                ],
                tick,
            );
        }
        StepState::Current => {
            painter.circle_stroke(center, diameter * 0.40, egui::Stroke::new(2.0, ACCENT));
            painter.circle_filled(center, diameter * 0.17, ACCENT);
        }
        StepState::Upcoming => {
            painter.circle_stroke(center, diameter * 0.40, egui::Stroke::new(1.5, MUTED));
        }
    }
}

/// Large circular loader shown while the MSI runs quietly (/qn) behind
/// this window: a muted track, a rotating accent arc, and the percentage
/// in the middle. `fraction` is the best-known progress (0.0..=1.0).
fn circular_loader(ui: &mut egui::Ui, fraction: f32) {
    let size = 96.0;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), size), egui::Sense::hover());
    let center = rect.center();
    let radius = size / 2.0 - 6.0;
    let painter = ui.painter();
    painter.circle_stroke(center, radius, egui::Stroke::new(6.0, BORDER));
    let time = ui.input(|i| i.time) as f32;
    let start = time * 2.4 - std::f32::consts::FRAC_PI_2;
    let sweep = std::f32::consts::TAU * (0.22 + 0.55 * fraction.clamp(0.0, 1.0));
    let points: Vec<egui::Pos2> = (0..=48)
        .map(|i| {
            let angle = start + sweep * (i as f32 / 48.0);
            center + egui::vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::line(points, egui::Stroke::new(6.0, ACCENT)));
    let percent = (fraction.clamp(0.0, 1.0) * 100.0).round() as i32;
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        format!("{percent}%"),
        egui::FontId::proportional(20.0),
        TEXT,
    );
    ui.ctx().request_repaint();
}

enum Msg {
    Editors(Vec<DetectedEditor>),
    Progress(f32, String),
    Done(Result<InstallSummary, String>),
}

pub(crate) fn run_gui(opts: SetupOptions) -> Result<i32, String> {
    // Window creation exactly as in v1.1.2, the last release whose
    // setup window was verified to open on the test PC: glow/OpenGL
    // renderer (eframe default), no window icon, fixed 820x540
    // non-resizable viewport. The v1.2.x changes here (window icon
    // from the logo PNG, wgpu renderer, centered/persist flags) left
    // the window created but never visible on that PC.
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VEYXON Setup")
            .with_inner_size([820.0, 540.0])
            .with_min_inner_size([820.0, 540.0])
            .with_resizable(false)
            .with_icon(egui::IconData {
                rgba: ICON_RGBA.to_vec(),
                width: 64,
                height: 64,
            }),
        ..Default::default()
    };
    // eframe can panic while creating the graphics context (it did
    // in v1.2.2). A panic must never kill a double-click silently:
    // catch it and return an error so the caller shows it on screen
    // and falls back to the visible passive install.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        eframe::run_native(
            "VEYXON Setup",
            options,
            Box::new(move |cc| {
                egui_extras::install_image_loaders(&cc.egui_ctx);
                apply_style(&cc.egui_ctx);
                Ok(Box::new(App::new(opts)))
            }),
        )
    }));
    match result {
        Ok(Ok(())) => Ok(0),
        Ok(Err(e)) => Err(format!("failed to open installer window: {e}")),
        Err(panic) => {
            let detail = panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown graphics error".to_string());
            Err(format!("failed to open installer window: {detail}"))
        }
    }
}

/// Style is applied once at startup, never rebuilt per frame.
fn apply_style(ctx: &egui::Context) {
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style.visuals.dark_mode = true;
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = BG;
    style.visuals.override_text_color = Some(TEXT);
    style.visuals.selection.bg_fill = ACCENT;
    style.visuals.hyperlink_color = egui::Color32::from_rgb(0x60, 0xA5, 0xFA);
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(14.0, 7.0);
    for state in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        state.corner_radius = egui::CornerRadius::same(7);
    }
    style.visuals.widgets.inactive.weak_bg_fill = CARD;
    style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER);
    style.visuals.widgets.hovered.weak_bg_fill = CARD_HOVER;
    style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, ACCENT);
    style.visuals.widgets.active.weak_bg_fill = CARD_HOVER;
    ctx.set_style_of(egui::Theme::Dark, style);
}

struct App {
    opts: SetupOptions,
    step: usize,
    existing: Option<ExistingInstall>,
    existing_checked: bool,
    choice: ExistingChoice,
    rx_detect: Option<Receiver<Option<ExistingInstall>>>,
    /// Action the Install/Finish screens are reporting on.
    action_done: SetupAction,
    editors: Vec<DetectedEditor>,
    editor_checked: Vec<bool>,
    editors_state: EditorsState,
    progress: f32,
    shown_progress: f32,
    status: String,
    log: Vec<String>,
    show_log: bool,
    rx: Option<Receiver<Msg>>,
    installing_since: Option<Instant>,
    summary: Option<InstallSummary>,
    error: Option<String>,
    confirm_cancel: bool,
}

#[derive(PartialEq)]
enum EditorsState {
    NotLoaded,
    Loading,
    Loaded,
}

impl App {
    fn new(opts: SetupOptions) -> Self {
        // Existing-install detection (registry scan on Windows) runs on a
        // worker thread so the Welcome screen never blocks.
        let (tx, rx_detect) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(detect_existing_install(
                &per_user_install_dir(),
                &per_machine_install_dir(),
            ));
        });
        Self {
            opts,
            step: 0,
            existing: None,
            existing_checked: false,
            choice: ExistingChoice::Upgrade,
            rx_detect: Some(rx_detect),
            action_done: SetupAction::Install,
            editors: Vec::new(),
            editor_checked: Vec::new(),
            editors_state: EditorsState::NotLoaded,
            progress: 0.0,
            shown_progress: 0.0,
            status: String::new(),
            log: Vec::new(),
            show_log: false,
            rx: None,
            installing_since: None,
            summary: None,
            error: None,
            confirm_cancel: false,
        }
    }

    fn busy(&self) -> bool {
        self.rx.is_some()
    }

    /// Editor discovery runs editor CLIs, which can take seconds.
    /// It must never run on the UI thread (that froze the window).
    fn load_editors_async(&mut self) {
        if self.editors_state != EditorsState::NotLoaded {
            return;
        }
        self.editors_state = EditorsState::Loading;
        let (tx, rx) = channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Editors(discover_editors()));
        });
    }

    fn chosen_action(&self) -> SetupAction {
        if self.existing.is_none() {
            return SetupAction::Install;
        }
        match self.choice {
            ExistingChoice::Upgrade => SetupAction::Install,
            ExistingChoice::Repair => SetupAction::Repair,
            ExistingChoice::Uninstall => SetupAction::Uninstall,
        }
    }

    fn start_install(&mut self) {
        self.action_done = self.chosen_action();
        self.step = 3;
        self.progress = 0.0;
        self.shown_progress = 0.0;
        self.error = None;
        self.log.clear();
        // Preview/stub builds have no embedded MSI: say so instantly and
        // in plain language instead of spinning into a technical error.
        if IS_STUB == "1" {
            self.status = String::new();
            self.error = Some(
                "This is a preview build of the installer, so it cannot install \
                 VEYXON yet. The release setup will install normally."
                    .to_string(),
            );
            return;
        }
        self.status = "Preparing…".to_string();
        self.installing_since = Some(Instant::now());
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let opts = SetupOptions {
            action: self.action_done.clone(),
            // /qn: no white Windows Installer window; the circular
            // loader on the installing screen is the progress UI.
            silent: true,
            passive: false,
            per_machine: self.opts.per_machine,
            install_dir: self.opts.install_dir.clone(),
            install_editors: None,
            add_to_path: self.opts.add_to_path,
            create_shortcuts: self.opts.create_shortcuts,
        };
        let selected: Vec<DetectedEditor> = if self.action_done != SetupAction::Install {
            Vec::new()
        } else {
            self.editors
                .iter()
                .zip(&self.editor_checked)
                .filter(|(_, c)| **c)
                .map(|(e, _)| e.clone())
                .collect()
        };
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let result = execute_install(&opts, &selected, &mut |f, msg| {
                let _ = tx2.send(Msg::Progress(f, msg.to_string()));
            });
            let _ = tx.send(Msg::Done(result));
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.rx_detect {
            ctx.request_repaint_after(Duration::from_millis(50));
            if let Ok(found) = rx.try_recv() {
                self.existing_checked = true;
                self.rx_detect = None;
                if let Some(existing) = found {
                    // Prefill scope/location so Upgrade/Repair/Uninstall
                    // act on the install that is actually there. The GUI
                    // only launches with default options, so nothing the
                    // user chose is being overridden.
                    self.opts.per_machine = existing.per_machine;
                    if let Some(dir) = &existing.install_dir {
                        self.opts.install_dir = Some(dir.display().to_string());
                    }
                    self.existing = Some(existing);
                }
            }
        }
        if self.busy() {
            // Keep the spinner/progress animating without a busy loop.
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        let Some(rx) = &self.rx else { return };
        let msgs: Vec<Msg> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        for msg in msgs {
            match msg {
                Msg::Editors(found) => {
                    self.editor_checked = vec![true; found.len()];
                    self.editors = found;
                    self.editors_state = EditorsState::Loaded;
                    self.rx = None;
                }
                Msg::Progress(f, text) => {
                    self.progress = f;
                    self.status = text.clone();
                    self.log.push(text);
                }
                Msg::Done(Ok(summary)) => {
                    self.summary = Some(summary);
                    self.rx = None;
                    self.installing_since = None;
                    self.step = 4;
                }
                Msg::Done(Err(e)) => {
                    self.log.push(e.clone());
                    self.error = Some(friendly_error(&e));
                    self.rx = None;
                    self.installing_since = None;
                }
            }
        }
    }
}

/// Plain-language error for the user; the raw text stays in Details log.
fn friendly_error(raw: &str) -> String {
    if raw.contains("exit code 1602") {
        "Installation was cancelled. Nothing was changed.".to_string()
    } else if raw.contains("exit code 1618") {
        "Another installation is already running. Wait for it to finish, then try again."
            .to_string()
    } else if raw.contains("exit code 1603") {
        "Windows could not complete the installation. Try again, or choose \
         \"Just for me\" which needs no administrator permission."
            .to_string()
    } else if raw.contains("msiexec") {
        "Windows Installer could not be started. Restart the PC and try again.".to_string()
    } else {
        "Installation could not be completed. Open Details below for the reason, then try again."
            .to_string()
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.poll(ctx);
        // Smooth progress so the bar glides instead of jumping/freezing.
        if (self.shown_progress - self.progress).abs() > 0.001 {
            self.shown_progress += (self.progress - self.shown_progress) * 0.12;
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        egui::Panel::left("rail")
            .exact_size(196.0)
            .frame(egui::Frame::new().fill(RAIL).inner_margin(22.0))
            .show(ui, |ui| self.rail(ui));

        egui::Panel::bottom("nav")
            .frame(
                egui::Frame::new()
                    .fill(RAIL)
                    .inner_margin(egui::Margin::symmetric(22, NAV_MARGIN_Y as i8)),
            )
            .show(ui, |ui| self.nav_bar(ui, ctx));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(40, CENTRAL_MARGIN_Y as i8)),
            )
            .show(ui, |ui| {
                // Every step scrolls vertically: on the Welcome step
                // with an existing install, the Uninstall card was cut
                // off at the bottom with no way to reach it.
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.step {
                        0 => self.welcome(ui),
                        1 => self.options(ui),
                        2 => self.editors_step(ui),
                        3 => self.installing(ui),
                        _ => self.finish(ui),
                    });
            });

        if self.confirm_cancel {
            egui::Window::new("Cancel setup?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("VEYXON will not be installed. Nothing has been changed yet.");
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized(BTN, egui::Button::new("Yes, cancel"))
                            .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if ui
                            .add_sized(BTN, egui::Button::new("Keep installing"))
                            .clicked()
                        {
                            self.confirm_cancel = false;
                        }
                    });
                });
        }
    }
}

impl App {
    fn rail(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(
                egui::Image::from_bytes("bytes://veyxon-mark.svg", MARK_SVG)
                    .fit_to_exact_size(egui::vec2(40.0, 40.0)),
            );
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new("VEYXON")
                        .size(16.0)
                        .strong()
                        .color(TEXT),
                );
                ui.label(egui::RichText::new("Setup").size(12.0).color(MUTED));
            });
        });
        ui.add_space(36.0);
        for (i, name) in STEPS.iter().enumerate() {
            let (state, color) = if i < self.step {
                (StepState::Done, SUCCESS)
            } else if i == self.step {
                (StepState::Current, TEXT)
            } else {
                (StepState::Upcoming, MUTED)
            };
            ui.horizontal(|ui| {
                step_badge(ui, state, 20.0);
                let mut label = egui::RichText::new(*name).size(14.0).color(color);
                if state == StepState::Current {
                    label = label.strong();
                }
                ui.label(label);
            });
            ui.add_space(14.0);
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.label(
                egui::RichText::new("Created by Piyush Verma")
                    .size(11.5)
                    .color(MUTED),
            );
        });
    }

    /// Footer like VS Code / Inno Setup: Back, primary, Cancel grouped right.
    fn nav_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("Step {} of {}", self.step + 1, STEPS.len()))
                    .size(12.0)
                    .color(MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Cancel (rightmost, as in Inno Setup)
                let can_cancel = self.step < 3 || (self.step == 3 && self.error.is_some());
                if ui
                    .add_enabled(can_cancel, egui::Button::new("Cancel").min_size(BTN))
                    .clicked()
                {
                    if self.error.is_some() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        self.confirm_cancel = true;
                    }
                }
                // Primary action
                let (label, enabled) = match self.step {
                    0 if !self.existing_checked => ("Checking...", false),
                    0 => match self.chosen_action() {
                        SetupAction::Repair => ("Repair", true),
                        SetupAction::Uninstall => ("Uninstall", true),
                        _ => ("Get Started", true),
                    },
                    1 => ("Continue", true),
                    2 => ("Install", self.editors_state == EditorsState::Loaded),
                    3 if self.error.is_some() => ("Retry", true),
                    3 => ("Installing...", false),
                    _ => ("Finish", true),
                };
                let primary =
                    egui::Button::new(egui::RichText::new(label).size(14.5).strong().color(TEXT))
                        .fill(ACCENT)
                        .min_size(BTN);
                let resp = ui.add_enabled(enabled, primary);
                if resp.hovered() && enabled {
                    // egui has no fill-on-hover for Button; cursor feedback instead.
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    match self.step {
                        // Repair/Uninstall skip Options + Editors.
                        0 if self.chosen_action() != SetupAction::Install => self.start_install(),
                        0 => self.step = 1,
                        1 => {
                            self.load_editors_async();
                            self.step = 2;
                        }
                        2 => self.start_install(),
                        3 => self.start_install(),
                        _ => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    }
                }
                // Back
                let can_back =
                    (self.step == 1 || self.step == 2) || (self.step == 3 && self.error.is_some());
                if ui
                    .add_enabled(can_back, egui::Button::new("Back").min_size(BTN))
                    .clicked()
                {
                    self.error = None;
                    // Repair/Uninstall came straight from Welcome.
                    if self.step == 3 && self.action_done != SetupAction::Install {
                        self.step = 0;
                    } else {
                        self.step -= 1;
                    }
                }
            });
        });
    }

    fn title(&self, ui: &mut egui::Ui, text: &str) {
        ui.label(egui::RichText::new(text).size(24.0).strong().color(TEXT));
        ui.add_space(6.0);
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::Image::from_bytes("bytes://veyxon-mark.svg", MARK_SVG)
                    .fit_to_exact_size(egui::vec2(60.0, 60.0)),
            );
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(format!("VEYXON {VERSION_STR}"))
                        .size(28.0)
                        .strong()
                        .color(TEXT),
                );
                ui.label(
                    egui::RichText::new("The easy, fast, strong and secure programming language.")
                        .size(14.5)
                        .color(MUTED),
                );
                ui.label(
                    egui::RichText::new("Created by Piyush Verma")
                        .size(13.0)
                        .color(MUTED),
                );
            });
        });
        ui.add_space(16.0);
        if let Some(existing) = self.existing.clone() {
            let version = existing.version.as_deref().unwrap_or("an earlier version");
            let where_ = existing
                .install_dir
                .as_ref()
                .map(|d| format!(" at {}", d.display()))
                .unwrap_or_default();
            info_card(
                ui,
                "VEYXON is already installed",
                &format!("Version {version} is installed{where_}. What would you like to do?"),
            );
            ui.add_space(12.0);
            let upgrade = is_upgrade(existing.version.as_deref(), VERSION_STR);
            let (title, desc) = if upgrade {
                (
                    format!("Upgrade to {VERSION_STR}"),
                    "Recommended. Keeps your location and settings.".to_string(),
                )
            } else {
                (
                    format!("Reinstall {VERSION_STR}"),
                    "Install this version again over the existing one.".to_string(),
                )
            };
            if option_card(
                ui,
                self.choice == ExistingChoice::Upgrade,
                &title,
                "Recommended",
                &desc,
            ) {
                self.choice = ExistingChoice::Upgrade;
            }
            ui.add_space(8.0);
            if option_card(
                ui,
                self.choice == ExistingChoice::Repair,
                "Repair",
                "",
                "Fix missing or damaged files in the current installation.",
            ) {
                self.choice = ExistingChoice::Repair;
            }
            ui.add_space(8.0);
            if option_card(
                ui,
                self.choice == ExistingChoice::Uninstall,
                "Uninstall",
                "",
                "Remove VEYXON from this PC. Your own .ve files are not touched.",
            ) {
                self.choice = ExistingChoice::Uninstall;
            }
        } else {
            if !self.existing_checked {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        egui::RichText::new("Checking for an existing installation...")
                            .size(13.0)
                            .color(MUTED),
                    );
                });
                ui.add_space(12.0);
            }
            info_card(
                ui,
                "Private by design",
                "This installer collects no personal data, sends no telemetry, and \
                 makes no network calls. Everything happens on this PC, fully offline.",
            );
            ui.add_space(12.0);
            info_card(
                ui,
                "Before you start",
                "The installer is currently unsigned, so Windows SmartScreen may \
                 show a warning. Code-signing is planned for a future release.",
            );
        }
        ui.add_space(16.0);
        ui.hyperlink_to(
            "Release notes",
            "https://github.com/piyushverma70/VEYXON_Language/releases",
        );
    }

    fn options(&mut self, ui: &mut egui::Ui) {
        self.title(ui, "Install options");
        ui.label(
            egui::RichText::new("Choose who VEYXON is installed for.")
                .size(14.0)
                .color(MUTED),
        );
        ui.add_space(OPT_SPACE_AFTER_SUBTITLE);
        if option_card(
            ui,
            !self.opts.per_machine,
            "Just for me",
            "Recommended",
            "Installs for your user account only. No administrator permission needed.",
        ) && self.opts.per_machine
        {
            self.opts.per_machine = false;
            self.opts.install_dir = None;
        }
        ui.add_space(OPT_SPACE_BETWEEN_CARDS);
        if option_card(
            ui,
            self.opts.per_machine,
            "For everyone",
            "",
            "Installs in Program Files for all users. Administrator permission required.",
        ) && !self.opts.per_machine
        {
            self.opts.per_machine = true;
            self.opts.install_dir = None;
        }
        ui.add_space(OPT_SPACE_AFTER_CARDS);
        ui.label(
            egui::RichText::new("Install location")
                .size(13.0)
                .strong()
                .color(TEXT),
        );
        ui.add_space(4.0);
        let current_dir = default_install_dir(&self.opts);
        ui.horizontal(|ui| {
            egui::Frame::new()
                .fill(CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .corner_radius(7.0)
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width((ui.available_width() - 190.0).max(120.0));
                    ui.label(
                        egui::RichText::new(current_dir.display().to_string())
                            .monospace()
                            .size(12.5)
                            .color(MUTED),
                    );
                });
            // Native folder picker (rfd). Modal by design: the OS dialog
            // owns input until the user picks or cancels.
            if ui
                .add_sized(egui::vec2(92.0, 36.0), egui::Button::new("Change..."))
                .clicked()
            {
                let start = if current_dir.is_dir() {
                    current_dir.clone()
                } else {
                    current_dir
                        .parent()
                        .map(|p| p.to_path_buf())
                        .unwrap_or_else(|| current_dir.clone())
                };
                if let Some(picked) = rfd::FileDialog::new()
                    .set_title("Choose VEYXON install folder")
                    .set_directory(&start)
                    .pick_folder()
                {
                    self.opts.install_dir = Some(picked.display().to_string());
                }
            }
            if self.opts.install_dir.is_some()
                && ui
                    .add_sized(egui::vec2(82.0, 36.0), egui::Button::new("Default"))
                    .clicked()
            {
                self.opts.install_dir = None;
            }
        });
        // Warn (don't block) when installing into a folder that already
        // holds unrelated files.
        if current_dir.is_dir()
            && !current_dir.join("bin").join("veyxon.exe").is_file()
            && std::fs::read_dir(&current_dir)
                .map(|mut d| d.next().is_some())
                .unwrap_or(false)
        {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(
                    "Note: this folder already contains other files. VEYXON will be \
                     installed into it alongside them.",
                )
                .size(12.5)
                .color(WARN),
            );
        }
        ui.add_space(OPT_SPACE_BEFORE_CHECKBOXES);
        ui.checkbox(
            &mut self.opts.add_to_path,
            "Add VEYXON to PATH (so `veyxon` works in any terminal)",
        );
        ui.checkbox(
            &mut self.opts.create_shortcuts,
            "Create Start Menu shortcut",
        );
        // Keep the last control clear of the viewport's bottom edge.
        ui.add_space(OPT_SPACE_AFTER_CHECKBOXES);
    }

    fn editors_step(&mut self, ui: &mut egui::Ui) {
        self.title(ui, "Editor extension");
        match self.editors_state {
            EditorsState::Loading | EditorsState::NotLoaded => {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        egui::RichText::new("Looking for VS Code and Antigravity...")
                            .size(14.0)
                            .color(MUTED),
                    );
                });
            }
            EditorsState::Loaded if self.editors.is_empty() => {
                ui.label(
                    egui::RichText::new(
                        "No supported editor was found on this PC. That is fine — \
                         VEYXON works from any terminal, and you can install the \
                         extension later from the editors folder in the install location.",
                    )
                    .size(14.0)
                    .color(MUTED),
                );
            }
            EditorsState::Loaded => {
                ui.label(
                    egui::RichText::new("Install the VEYXON extension into:")
                        .size(14.0)
                        .color(MUTED),
                );
                ui.add_space(14.0);
                for (i, editor) in self.editors.iter().enumerate() {
                    egui::Frame::new()
                        .fill(CARD)
                        .stroke(egui::Stroke::new(1.0_f32, BORDER))
                        .corner_radius(9.0)
                        .inner_margin(egui::Margin::symmetric(14, 11))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut self.editor_checked[i], "");
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{}  {}",
                                            editor.display_name, editor.version_line
                                        ))
                                        .size(14.5)
                                        .strong()
                                        .color(TEXT),
                                    );
                                    ui.label(
                                        egui::RichText::new(editor.cli_path.display().to_string())
                                            .size(11.5)
                                            .color(MUTED),
                                    );
                                });
                            });
                        });
                    ui.add_space(8.0);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Select all").clicked() {
                        self.editor_checked.iter_mut().for_each(|c| *c = true);
                    }
                    if ui.button("Select none").clicked() {
                        self.editor_checked.iter_mut().for_each(|c| *c = false);
                    }
                });
                ui.add_space(14.0);
                ui.label(
                    egui::RichText::new("Your editor settings and icon theme will not be changed.")
                        .size(12.5)
                        .color(MUTED),
                );
            }
        }
    }

    fn installing(&mut self, ui: &mut egui::Ui) {
        self.title(
            ui,
            match self.action_done {
                SetupAction::Repair => "Repairing VEYXON",
                SetupAction::Uninstall => "Uninstalling VEYXON",
                _ => "Installing VEYXON",
            },
        );
        ui.add_space(14.0);
        if let Some(err) = self.error.clone() {
            egui::Frame::new()
                .fill(egui::Color32::from_rgb(0x2A, 0x14, 0x1C))
                .stroke(egui::Stroke::new(1.0_f32, ERROR))
                .corner_radius(9.0)
                .inner_margin(16.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        egui::RichText::new(match self.action_done {
                            SetupAction::Repair => "Repair could not be completed",
                            SetupAction::Uninstall => "Uninstall could not be completed",
                            _ => "Installation could not be completed",
                        })
                        .size(15.5)
                        .strong()
                        .color(ERROR),
                    );
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(err).size(13.5).color(TEXT));
                });
        } else {
            circular_loader(ui, self.shown_progress);
            ui.add_space(18.0);
            ui.add(
                egui::ProgressBar::new(self.shown_progress.clamp(0.0, 1.0))
                    // Percentage is shown inside the circular loader.
                    .fill(ACCENT)
                    .desired_height(8.0)
                    .animate(true),
            );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                // No second spinner: the circular loader above is it.
                ui.label(egui::RichText::new(&self.status).size(14.0).color(TEXT));
                if let Some(since) = self.installing_since {
                    ui.label(
                        egui::RichText::new(format!("· {}s elapsed", since.elapsed().as_secs()))
                            .size(12.0)
                            .color(MUTED),
                    );
                }
            });
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("Windows Installer is running quietly in the background — no extra window will appear. This usually takes under a minute; please keep this window open.")
                    .size(12.5)
                    .color(MUTED),
            );
        }
        if !self.log.is_empty() {
            ui.add_space(20.0);
            ui.checkbox(&mut self.show_log, "Details");
            if self.show_log {
                egui::Frame::new()
                    .fill(CARD)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER))
                    .corner_radius(7.0)
                    .inner_margin(10.0)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(130.0)
                            .show(ui, |ui| {
                                for line in &self.log {
                                    ui.label(
                                        egui::RichText::new(line)
                                            .monospace()
                                            .size(11.5)
                                            .color(MUTED),
                                    );
                                }
                            });
                    });
                if ui.button("Copy log").clicked() {
                    ui.ctx().copy_text(self.log.join("\n"));
                }
            }
        }
    }

    fn finish(&mut self, ui: &mut egui::Ui) {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            step_badge(ui, StepState::Done, 44.0);
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(match self.action_done {
                        SetupAction::Repair => "VEYXON has been repaired".to_string(),
                        SetupAction::Uninstall => "VEYXON has been removed".to_string(),
                        _ => format!("VEYXON {VERSION_STR} is ready"),
                    })
                    .size(24.0)
                    .strong()
                    .color(TEXT),
                );
                ui.label(
                    egui::RichText::new("Created by Piyush Verma")
                        .size(13.0)
                        .color(MUTED),
                );
            });
        });
        ui.add_space(24.0);
        if let Some(summary) = &self.summary {
            let rows: Vec<(Option<bool>, String, egui::Color32)> = {
                let mut v = vec![
                    (
                        None,
                        match self.action_done {
                            SetupAction::Repair => {
                                format!("Repaired at  {}", summary.target_dir.display())
                            }
                            SetupAction::Uninstall => {
                                format!("Removed from  {}", summary.target_dir.display())
                            }
                            _ => format!("Installed to  {}", summary.target_dir.display()),
                        },
                        TEXT,
                    ),
                    (
                        None,
                        if self.opts.per_machine {
                            "Scope  For everyone".into()
                        } else {
                            "Scope  Just for me".into()
                        },
                        TEXT,
                    ),
                    (
                        None,
                        if self.opts.add_to_path {
                            "PATH  Added — `veyxon` works in any new terminal".into()
                        } else {
                            "PATH  Not added".into()
                        },
                        TEXT,
                    ),
                ];
                for outcome in &summary.editor_outcomes {
                    if outcome.success {
                        v.push((
                            Some(true),
                            format!("Extension installed in {}", outcome.display_name),
                            SUCCESS,
                        ));
                    } else {
                        v.push((
                            Some(false),
                            format!(
                                "Extension could not be installed in {} — install it later from the editors folder.",
                                outcome.display_name
                            ),
                            WARN,
                        ));
                    }
                }
                v
            };
            egui::Frame::new()
                .fill(CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .corner_radius(9.0)
                .inner_margin(16.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (badge, line, color) in rows {
                        ui.horizontal(|ui| {
                            // Drawn circular tick / warning badge; the
                            // ✓/⚠ glyphs rendered as tofu rectangles.
                            match badge {
                                Some(true) => step_badge(ui, StepState::Done, 18.0),
                                Some(false) => {
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(18.0, 18.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(rect.center(), 8.1, WARN);
                                    ui.painter().text(
                                        rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "!",
                                        egui::FontId::proportional(12.0),
                                        egui::Color32::BLACK,
                                    );
                                }
                                None => {}
                            }
                            ui.label(egui::RichText::new(line).size(13.5).color(color));
                        });
                        ui.add_space(5.0);
                    }
                });
        }
        if self.action_done == SetupAction::Uninstall {
            ui.add_space(22.0);
            ui.label(
                egui::RichText::new(
                    "Your own .ve files were not touched. You can reinstall VEYXON any time.",
                )
                .size(14.0)
                .color(TEXT),
            );
            return;
        }
        ui.add_space(22.0);
        ui.label(
            egui::RichText::new("Try it now — open a new terminal and run:")
                .size(14.0)
                .color(TEXT),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            egui::Frame::new()
                .fill(CARD)
                .stroke(egui::Stroke::new(1.0_f32, BORDER))
                .corner_radius(7.0)
                .inner_margin(egui::Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new("veyxon --version")
                            .monospace()
                            .size(14.0)
                            .color(TEXT),
                    );
                });
            if ui
                .add_sized(egui::vec2(84.0, 36.0), egui::Button::new("Copy"))
                .clicked()
            {
                ui.ctx().copy_text("veyxon --version".to_string());
            }
        });
        ui.add_space(16.0);
        ui.hyperlink_to(
            "Open documentation",
            "https://github.com/piyushverma70/VEYXON_Language",
        );
    }
}

fn info_card(ui: &mut egui::Ui, heading: &str, body: &str) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER))
        .corner_radius(9.0)
        .inner_margin(16.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(heading).size(14.0).strong().color(TEXT));
            ui.add_space(4.0);
            ui.label(egui::RichText::new(body).size(13.0).color(MUTED));
        });
}

fn option_card(ui: &mut egui::Ui, selected: bool, title: &str, badge: &str, desc: &str) -> bool {
    let frame = egui::Frame::new()
        .fill(if selected { CARD_HOVER } else { CARD })
        .stroke(egui::Stroke::new(
            if selected { 2.0_f32 } else { 1.0_f32 },
            if selected { ACCENT } else { BORDER },
        ))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(18, OPT_CARD_MARGIN_Y));
    let resp = frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // Drawn radio circle: the ◉/○ glyphs are missing from
                // the bundled font and rendered as tofu rectangles.
                step_badge(
                    ui,
                    if selected {
                        StepState::Current
                    } else {
                        StepState::Upcoming
                    },
                    18.0,
                );
                ui.label(egui::RichText::new(title).size(16.0).strong().color(TEXT));
                if !badge.is_empty() {
                    ui.label(
                        egui::RichText::new(badge)
                            .size(11.5)
                            .strong()
                            .color(SUCCESS),
                    );
                }
            });
            ui.add_space(3.0);
            ui.label(egui::RichText::new(desc).size(13.0).color(MUTED));
        })
        .response;
    let resp = resp.interact(egui::Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    /// Regression (physical-PC audit 2026-12-28): the Options page's
    /// last checkbox was clipped at the bottom of the fixed 820x540
    /// window. Estimate the page height with conservative element
    /// heights and assert it fits the central viewport, so spacing
    /// changes cannot silently reintroduce the clipping. (The
    /// non-empty-folder warning adds two lines and scrolls; that is
    /// the ScrollArea's job, not this budget's.)
    #[test]
    fn options_page_fits_viewport() {
        let viewport = WINDOW_H - (BTN.y + 2.0 * NAV_MARGIN_Y) - 2.0 * CENTRAL_MARGIN_Y;
        // Conservative per-element heights (font size * ~1.35 line
        // height, rounded up) + egui item spacing between widgets.
        let title = 34.0 + 6.0; // 24pt label + title() space
        let subtitle = 20.0;
        let card = 2.0 * OPT_CARD_MARGIN_Y as f32 + 22.0 + 3.0 + 19.0;
        let location_label = 19.0 + 4.0;
        let location_row = 38.0;
        let checkbox = 22.0;
        let item_spacing = 12.0 * 4.0; // ~12 stacked widgets
        let content = title
            + subtitle
            + OPT_SPACE_AFTER_SUBTITLE
            + card
            + OPT_SPACE_BETWEEN_CARDS
            + card
            + OPT_SPACE_AFTER_CARDS
            + location_label
            + location_row
            + OPT_SPACE_BEFORE_CHECKBOXES
            + checkbox
            + checkbox
            + OPT_SPACE_AFTER_CHECKBOXES
            + item_spacing;
        assert!(
            content <= viewport,
            "Options page estimated {content:.0}px > viewport {viewport:.0}px: \
             last checkbox would clip at 820x540"
        );
    }
}
