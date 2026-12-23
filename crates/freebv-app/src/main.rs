//! FreeBV application entry point.
//!
//! On Windows, release builds use the GUI subsystem, so starting FreeBV
//! doesn't open a console window next to the viewer. The command-line
//! modes attach to the terminal they were started from instead.
//!
//! ```text
//! freebv [board] [pdf]             open the viewer, optionally with a board,
//!                                  a PDF (schematic, layout), or both
//! freebv info <file>...            detect the format and print a summary
//! freebv convert <in> <out.bvr>    convert any supported file to BVR3
//! freebv --register-file-types [--pdf] [ext...]
//!                                  make FreeBV the default app for board
//!                                  files (all, or the listed extensions),
//!                                  and with --pdf for PDFs; for installers
//! freebv --unregister-file-types   undo it
//! ```

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod admin_ui;
mod ai;
mod app;
mod assoc;
mod camera;
mod crash;
mod device_ui;
mod diode;
mod donors;
mod edited;
mod export;
mod ext;
mod glyphs;
mod guide_run_ui;
mod guides_ui;
mod icons;
mod install;
mod jobs_ui;
mod key_prompt;
mod keys;
mod library_ui;
mod meter;
mod netlines;
mod notes;
mod notes_sync;
mod notes_ui;
mod paths;
mod perf;
mod pictures;
mod plugins;
mod pours;
mod readings_ui;
mod release_sign;
mod render;
mod scene;
mod schematic;
mod search;
mod server_ai_admin;
mod server_blocked;
mod server_browser;
mod server_devices;
mod server_groups;
mod server_plugins;
mod server_plugins_admin;
mod server_submissions;
mod server_submit;
mod servers_ui;
mod settings;
#[cfg(test)]
mod softshot;
mod theme;
mod tracing;
mod tracks;
mod update;
mod window_icon;
mod winsys;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn info(path: &Path) -> Result<(), String> {
    let loaded = freebv_formats::load_path(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let board = &loaded.board;
    println!("{}", path.display());
    println!("  format:  {}", loaded.format_name);
    println!("  summary: {}", board.summary());
    if board.outline_is_generated {
        println!("  outline: none in file, using pin bounding box");
    }
    if let Some(r) = board.bounds() {
        println!(
            "  size:    {:.0} x {:.0} mil ({:.1} x {:.1} mm)",
            r.width(),
            r.height(),
            r.width() * 0.0254,
            r.height() * 0.0254
        );
    }
    Ok(())
}

fn convert(input: &Path, output: &Path) -> Result<(), String> {
    let loaded =
        freebv_formats::load_path(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let text = freebv_formats::export::bvr3::write(&loaded.board);
    std::fs::write(output, text).map_err(|e| format!("{}: {e}", output.display()))?;
    println!("wrote {} ({})", output.display(), loaded.board.summary());
    Ok(())
}

/// `--register-file-types [--pdf] [ext...]`.
fn register(args: &[String]) -> Result<(), String> {
    let mut sel = assoc::Selection::default();
    let mut exts = Vec::new();
    for a in args {
        if a == "--pdf" {
            sel.pdf = true;
            continue;
        }
        let e = a.trim_start_matches('.').to_ascii_lowercase();
        let t = assoc::BOARD_TYPES
            .iter()
            .find(|t| t.ext == e)
            .ok_or_else(|| format!("unknown file type .{e}"))?;
        exts.push(t.ext);
    }
    if !exts.is_empty() {
        sel.exts = exts;
    }
    println!("{}", assoc::register(&sel)?);
    Ok(())
}

fn usage() -> ExitCode {
    eprintln!(
        "usage:\n  freebv [board file] [pdf file]\n  freebv info <file>...\n  freebv convert <input> <output.bvr>\n  freebv --register-file-types [--pdf] [ext...]\n  freebv --unregister-file-types\n{}",
        plugins::cli::USAGE
    );
    ExitCode::from(2)
}

fn run_viewer(files: Vec<PathBuf>) -> ExitCode {
    let window_system = winsys::load();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("FreeBV")
        .with_app_id("freebv")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([480.0, 320.0])
        .with_drag_and_drop(true);
    if let Some(icon) = window_icon::icon() {
        viewport = viewport.with_icon(icon);
    }
    #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(unused_mut))]
    let mut options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let force = match window_system {
            winsys::WindowSystem::Auto => None,
            w => Some(w),
        };
        if let Some(w) = force {
            options.event_loop_builder = Some(Box::new(move |b| {
                use winit::platform::wayland::EventLoopBuilderExtWayland;
                use winit::platform::x11::EventLoopBuilderExtX11;
                if w == winsys::WindowSystem::X11 {
                    b.with_x11();
                } else {
                    b.with_wayland();
                }
            }));
        }
    }
    assoc::install_open_handler();
    let request = assoc::OpenRequest::from_paths(files);
    let data = freebv_store::Store::default_dir();
    let crash = data.as_ref().and_then(|d| crash::take_new(&crash::dir(d)));
    if let Some(d) = data {
        crash::install(d);
    }
    perf::mark("starting the window");
    let result = eframe::run_native(
        "FreeBV",
        options,
        Box::new(move |cc| {
            assoc::set_context(&cc.egui_ctx);
            let mut app = app::FreeBv::new(cc);
            app.crash_report = crash;
            app.window_system = window_system;
            app.open_request(request);
            Ok(Box::new(app))
        }),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    perf::start();
    // Old macOS versions pass a process serial number when Finder starts
    // an app; it is not a file.
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("-psn_"))
        .collect();
    let viewer = match args.first().map(String::as_str) {
        None => true,
        Some(f) => !matches!(f, "info" | "convert" | "plugin" | "help") && !f.starts_with('-'),
    };
    if !viewer {
        freebv_os::attach_parent_console();
    }
    let result = match args.first().map(String::as_str) {
        Some("info") if args.len() >= 2 => {
            let mut failed = false;
            for f in &args[1..] {
                if let Err(e) = info(Path::new(f)) {
                    eprintln!("error: {e}");
                    failed = true;
                }
            }
            if failed {
                Err(String::new())
            } else {
                Ok(())
            }
        }
        Some("convert") if args.len() == 3 => convert(Path::new(&args[1]), Path::new(&args[2])),
        Some("plugin") => plugins::cli::run(&args[1..]),
        Some("--register-file-types") => register(&args[1..]),
        Some("--unregister-file-types") if args.len() == 1 => {
            assoc::unregister().map(|m| println!("{m}"))
        }
        None => return run_viewer(Vec::new()),
        Some("-h" | "--help" | "help") => return usage(),
        Some(f) if !matches!(f, "info" | "convert" | "plugin") && !f.starts_with('-') => {
            return run_viewer(args.iter().map(PathBuf::from).collect())
        }
        _ => return usage(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if !e.is_empty() {
                eprintln!("error: {e}");
            }
            ExitCode::FAILURE
        }
    }
}
