//! FreeBV application entry point.
//!
//! ```text
//! freebv [file]                    open the viewer, optionally with a board
//! freebv info <file>...            detect the format and print a summary
//! freebv convert <in> <out.bvr>    convert any supported file to BVR3
//! ```

mod app;
mod camera;
mod crash;
mod export;
mod fz_key;
mod guides_ui;
mod icons;
mod install;
mod jobs_ui;
mod keys;
mod library_ui;
mod meter;
mod notes;
mod render;
mod scene;
mod schematic;
mod search;
mod settings;
#[cfg(test)]
mod softshot;
mod theme;
mod tracing;
mod update;

use std::path::Path;
use std::process::ExitCode;

fn info(path: &Path) -> Result<(), String> {
    let loaded = freebv_formats::load_path(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let board = &loaded.board;
    println!("{}", path.display());
    println!("  format:  {}", loaded.format);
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

fn usage() -> ExitCode {
    eprintln!(
        "usage:\n  freebv [board file]\n  freebv info <file>...\n  freebv convert <input> <output.bvr>"
    );
    ExitCode::from(2)
}

fn run_viewer(file: Option<&str>) -> ExitCode {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("FreeBV")
            .with_app_id("freebv")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([480.0, 320.0])
            .with_drag_and_drop(true),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let file = file.map(std::path::PathBuf::from);
    let data = freebv_store::Store::default_dir();
    let crash = data.as_ref().and_then(|d| crash::take_new(&crash::dir(d)));
    if let Some(d) = data {
        crash::install(d);
    }
    let result = eframe::run_native(
        "FreeBV",
        options,
        Box::new(move |cc| {
            let mut app = app::FreeBv::new(cc);
            app.crash_report = crash;
            if let Some(f) = file {
                app.open(f);
            }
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
    let args: Vec<String> = std::env::args().skip(1).collect();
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
        None => return run_viewer(None),
        Some("-h" | "--help" | "help") => return usage(),
        Some(f) if args.len() == 1 && !matches!(f, "info" | "convert") => {
            return run_viewer(Some(f))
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
