//! FreeBV application entry point.
//!
//! The egui/wgpu viewer is not built yet. For now this binary is a small
//! command-line tool for checking the parsers against real files:
//!
//! ```text
//! freebv info <file>...            detect the format and print a summary
//! freebv convert <in> <out.bvr>    convert any supported file to BVR3
//! ```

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
    eprintln!("usage:\n  freebv info <file>...\n  freebv convert <input> <output.bvr>");
    ExitCode::from(2)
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
