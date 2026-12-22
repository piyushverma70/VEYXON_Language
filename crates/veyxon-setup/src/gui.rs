//! Graphical installer (egui/eframe), 5-step flow per VEYXON_INSTALLER_GUI_SPEC.md.
//!
//! Privacy (DPDP): this installer collects no personal data, sends no
//! telemetry, and makes no network calls. Everything happens on this PC.

use crate::editors::{discover_editors, DetectedEditor};
use crate::{default_install_dir, execute_install, InstallSummary, SetupOptions, VERSION_STR};
use eframe::egui;
use std::sync::mpsc::{channel, Receiver};

const NAVY: egui::Color32 = egui::Color32::from_rgb(0x0B, 0x12, 0x26);
const PANEL: egui::Color32 = egui::Color32::from_rgb(0x11, 0x1B, 0x38);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(0x7C, 0x3A, 0xED);
const MUTED: egui::Color32 = egui::Color32::from_rgb(0x94, 0xA3, 0xB8);
const LOGO_SVG: &[u8] = include_bytes!("../../../assets/brand/veyxon-logo.svg");
const STEPS: [&str; 5] = ["Welcome", "Options", "Editors", "Install", "Finish"];

enum Msg {
    Progress(f32, String),
    Done(Result<InstallSummary, String>),
}

pub(crate) fn run_gui(opts: SetupOptions) -> Result<i32, String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VEYXON Setup")
            .with_inner_size([880.0, 560.0])
            .with_resizable(false),
        ..Default::default()
    };
    eframe::run_native(
        "VEYXON Setup",
        options,
        Box::new(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(App::new(opts)))
        }),
    )
    .map_err(|e| format!("failed to open installer window: {e}"))?;
    Ok(0)
}

struct App {
    opts: SetupOptions,
    step: usize,
    editors: Vec<DetectedEditor>,
    editor_checked: Vec<bool>,
    editors_loaded: bool,
    progress: f32,
    status: String,
    log: Vec<String>,
    show_log: bool,
    rx: Option<Receiver<Msg>>,
    summary: Option<InstallSummary>,
    error: Option<String>,
    confirm_cancel: bool,
}

impl App {
    fn new(opts: SetupOptions) -> Self {
        Self {
            opts,
            step: 0,
            editors: Vec::new(),
            editor_checked: Vec::new(),
            editors_loaded: false,
            progress: 0.0,
            status: String::new(),
            log: Vec::new(),
            show_log: false,
            rx: None,
            summary: None,
            error: None,
            confirm_cancel: false,
        }
    }

    fn start_install(&mut self) {
        self.step = 3;
        self.progress = 0.0;
        self.error = None;
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let opts = SetupOptions {
            action: crate::SetupAction::Install,
            silent: false,
            passive: true,
            per_machine: self.opts.per_machine,
            install_dir: self.opts.install_dir.clone(),
            install_editors: None,
            add_to_path: self.opts.add_to_path,
            create_shortcuts: self.opts.create_shortcuts,
        };
        let selected: Vec<DetectedEditor> = self
            .editors
            .iter()
            .zip(&self.editor_checked)
            .filter(|(_, c)| **c)
            .map(|(e, _)| e.clone())
            .collect();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let result = execute_install(&opts, &selected, &mut |f, msg| {
                let _ = tx2.send(Msg::Progress(f, msg.to_string()));
            });
            let _ = tx.send(Msg::Done(result));
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        ctx.request_repaint();
        let msgs: Vec<Msg> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        for msg in msgs {
            match msg {
                Msg::Progress(f, text) => {
                    self.progress = f;
                    self.status = text.clone();
                    self.log.push(text);
                }
                Msg::Done(Ok(summary)) => {
                    self.summary = Some(summary);
                    self.rx = None;
                    self.step = 4;
                }
                Msg::Done(Err(e)) => {
                    self.error = Some(e);
                    self.rx = None;
                }
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        let mut style = (*ctx.style()).clone();
        style.visuals.dark_mode = true;
        style.visuals.panel_fill = NAVY;
        style.visuals.window_fill = NAVY;
        style.visuals.override_text_color = Some(egui::Color32::WHITE);
        style.visuals.selection.bg_fill = ACCENT;
        ctx.set_style(style);

        egui::SidePanel::left("rail")
            .exact_width(200.0)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(20.0))
            .show(ctx, |ui| {
                ui.add(
                    egui::Image::from_bytes("bytes://veyxon-logo.svg", LOGO_SVG).max_width(160.0),
                );
                ui.add_space(28.0);
                for (i, name) in STEPS.iter().enumerate() {
                    let (mark, color) = if i < self.step {
                        ("✓", ACCENT)
                    } else if i == self.step {
                        ("●", egui::Color32::WHITE)
                    } else {
                        ("○", MUTED)
                    };
                    ui.horizontal(|ui| {
                        ui.colored_label(color, mark);
                        ui.colored_label(color, *name);
                    });
                    ui.add_space(10.0);
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.colored_label(MUTED, "Created by Piyush Verma");
                });
            });

        egui::TopBottomPanel::bottom("nav")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(14.0))
            .show(ctx, |ui| self.nav_bar(ui, ctx));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(NAVY).inner_margin(32.0))
            .show(ctx, |ui| match self.step {
                0 => self.welcome(ui),
                1 => self.options(ui),
                2 => self.editors_step(ui),
                3 => self.installing(ui),
                _ => self.finish(ui),
            });

        if self.confirm_cancel {
            egui::Window::new("Cancel setup?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("VEYXON will not be installed. Nothing has been changed yet.");
                    ui.horizontal(|ui| {
                        if ui.button("Yes, cancel").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        if ui.button("Keep installing").clicked() {
                            self.confirm_cancel = false;
                        }
                    });
                });
        }
    }
}

impl App {
    fn nav_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            if self.step > 0 && self.step < 3 && ui.button("Back").clicked() {
                self.step -= 1;
            }
            if self.step < 3 && ui.button("Cancel").clicked() {
                self.confirm_cancel = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = match self.step {
                    0 => "Get Started",
                    1 => "Continue",
                    2 => "Install",
                    4 => "Finish",
                    _ => "",
                };
                if self.step == 3 {
                    ui.add_enabled(false, egui::Button::new("Installing..."));
                } else if ui
                    .add(
                        egui::Button::new(label)
                            .fill(ACCENT)
                            .min_size(egui::vec2(140.0, 38.0)),
                    )
                    .clicked()
                {
                    match self.step {
                        0 => self.step = 1,
                        1 => {
                            if !self.editors_loaded {
                                self.editors = discover_editors();
                                self.editor_checked = vec![true; self.editors.len()];
                                self.editors_loaded = true;
                            }
                            self.step = 2;
                        }
                        2 => self.start_install(),
                        _ => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    }
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.add_space(30.0);
        ui.add(egui::Image::from_bytes("bytes://veyxon-logo.svg", LOGO_SVG).max_width(340.0));
        ui.add_space(18.0);
        ui.heading(format!("VEYXON {VERSION_STR}"));
        ui.label("The easy, fast, strong and secure programming language.");
        ui.colored_label(MUTED, "Created by Piyush Verma");
        ui.add_space(24.0);
        ui.colored_label(
            MUTED,
            "Privacy: this installer collects no personal data, sends no \
             telemetry, and makes no network calls. Everything happens on \
             this PC, fully offline.",
        );
        ui.add_space(8.0);
        ui.colored_label(
            MUTED,
            "Note: the installer is currently unsigned, so Windows \
             SmartScreen may show a warning. Code-signing is planned for a \
             future release.",
        );
        ui.hyperlink_to(
            "Release notes",
            "https://github.com/piyushverma70/VEYXON_Language/releases",
        );
    }

    fn options(&mut self, ui: &mut egui::Ui) {
        ui.heading("Install options");
        ui.add_space(14.0);
        let card = |ui: &mut egui::Ui, selected: bool, title: &str, desc: &str| -> bool {
            let frame = egui::Frame::new()
                .fill(PANEL)
                .stroke(egui::Stroke::new(
                    if selected { 2.0_f32 } else { 1.0_f32 },
                    if selected { ACCENT } else { MUTED },
                ))
                .corner_radius(10.0)
                .inner_margin(16.0);
            let resp = frame
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(egui::RichText::new(title).size(16.0).strong());
                    ui.colored_label(MUTED, desc);
                })
                .response;
            resp.interact(egui::Sense::click()).clicked()
        };
        if card(
            ui,
            !self.opts.per_machine,
            "Just for me  (Recommended)",
            "Installs for your user account only. No administrator permission needed.",
        ) {
            self.opts.per_machine = false;
        }
        ui.add_space(10.0);
        if card(
            ui,
            self.opts.per_machine,
            "For everyone",
            "Installs in Program Files for all users. Administrator permission required.",
        ) {
            self.opts.per_machine = true;
        }
        ui.add_space(16.0);
        ui.label("Install location:");
        ui.monospace(default_install_dir(&self.opts).display().to_string());
        ui.add_space(12.0);
        ui.checkbox(
            &mut self.opts.add_to_path,
            "Add VEYXON to PATH (so `veyxon` works in any terminal)",
        );
        ui.checkbox(
            &mut self.opts.create_shortcuts,
            "Create Start Menu shortcut",
        );
    }

    fn editors_step(&mut self, ui: &mut egui::Ui) {
        ui.heading("Editor extension");
        ui.add_space(10.0);
        if self.editors.is_empty() {
            ui.label(
                "No supported editor found. You can install the extension \
                 later from the editors folder inside the install location.",
            );
            return;
        }
        ui.label("Install the VEYXON extension into:");
        ui.add_space(8.0);
        for (i, editor) in self.editors.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.editor_checked[i], "");
                ui.vertical(|ui| {
                    ui.label(format!(
                        "{}  ({})",
                        editor.display_name, editor.version_line
                    ));
                    ui.colored_label(MUTED, editor.cli_path.display().to_string());
                });
            });
            ui.add_space(6.0);
        }
        ui.horizontal(|ui| {
            if ui.button("Select all").clicked() {
                self.editor_checked.iter_mut().for_each(|c| *c = true);
            }
            if ui.button("Select none").clicked() {
                self.editor_checked.iter_mut().for_each(|c| *c = false);
            }
        });
        ui.add_space(10.0);
        ui.colored_label(
            MUTED,
            "Your editor settings and icon theme will not be changed.",
        );
    }

    fn installing(&mut self, ui: &mut egui::Ui) {
        ui.heading("Installing VEYXON");
        ui.add_space(20.0);
        if let Some(err) = &self.error {
            ui.colored_label(
                egui::Color32::from_rgb(0xF8, 0x71, 0x71),
                "Installation could not be completed.",
            );
            ui.label(err.clone());
            ui.add_space(12.0);
            if ui.button("Retry").clicked() {
                self.start_install();
            }
        } else {
            ui.add(
                egui::ProgressBar::new(self.progress)
                    .show_percentage()
                    .fill(ACCENT)
                    .desired_height(18.0),
            );
            ui.add_space(10.0);
            ui.label(&self.status);
        }
        ui.add_space(16.0);
        ui.checkbox(&mut self.show_log, "Details");
        if self.show_log {
            egui::ScrollArea::vertical()
                .max_height(160.0)
                .show(ui, |ui| {
                    for line in &self.log {
                        ui.monospace(line);
                    }
                });
            if ui.button("Copy log").clicked() {
                ui.ctx().copy_text(self.log.join("\n"));
            }
        }
    }

    fn finish(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        ui.colored_label(ACCENT, egui::RichText::new("✓").size(40.0));
        ui.heading(format!("VEYXON {VERSION_STR} is ready"));
        ui.colored_label(MUTED, "Created by Piyush Verma");
        ui.add_space(16.0);
        if let Some(summary) = &self.summary {
            ui.label(format!("Installed to: {}", summary.target_dir.display()));
            ui.label(if self.opts.per_machine {
                "Scope: For everyone"
            } else {
                "Scope: Just for me"
            });
            ui.label(if self.opts.add_to_path {
                "PATH: added"
            } else {
                "PATH: not added"
            });
            for outcome in &summary.editor_outcomes {
                if outcome.success {
                    ui.label(format!("✓ Extension installed in {}", outcome.display_name));
                } else {
                    ui.colored_label(
                        egui::Color32::from_rgb(0xFB, 0xBF, 0x24),
                        format!(
                            "⚠ Extension failed in {} — you can install it later from the editors folder.",
                            outcome.display_name
                        ),
                    );
                }
            }
        }
        ui.add_space(18.0);
        ui.label("Try it now — open a new terminal and run:");
        ui.horizontal(|ui| {
            ui.monospace("veyxon --version");
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text("veyxon --version".to_string());
            }
        });
        ui.add_space(12.0);
        ui.hyperlink_to(
            "Open Documentation",
            "https://github.com/piyushverma70/VEYXON_Language",
        );
    }
}
