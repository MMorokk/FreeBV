//! Tests against the openly licensed sample schematics in `tests/fixtures/`.
//!
//! They need the pdfium library (see `src/engine.rs`). Without it they print
//! a note and pass, unless `FREEBV_REQUIRE_PDFIUM` is set, as it is in CI.

use std::path::PathBuf;

use freebv_pdf::{search, Document, PRect, RenderOptions, SearchOptions};

fn fixtures() -> PathBuf {
    std::env::var_os("FREEBV_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures"))
}

fn engine_or_skip() -> bool {
    match freebv_pdf::engine::engine() {
        Ok(_) => true,
        Err(e) => {
            if std::env::var_os("FREEBV_REQUIRE_PDFIUM").is_some() {
                panic!("{e}");
            }
            eprintln!("skipping: {e}");
            false
        }
    }
}

/// (board, schematic) pairs from the same projects.
fn pairs() -> Vec<(PathBuf, PathBuf)> {
    let root = fixtures();
    let pairs = [
        ("brd/mlab-ALTIMET02.brd", "brd/mlab-ALTIMET02-schematic.pdf"),
        (
            "gencad/stackchan-m5-pantilt.cad",
            "gencad/stackchan-m5-pantilt-schematic.pdf",
        ),
    ];
    pairs
        .iter()
        .map(|(b, s)| (root.join(b), root.join(s)))
        .filter(|(b, s)| {
            let ok = b.is_file() && s.is_file();
            if !ok {
                eprintln!("skipping: missing {}", s.display());
            }
            ok
        })
        .collect()
}

#[test]
fn board_parts_are_found_in_their_schematic() {
    if !engine_or_skip() {
        return;
    }
    for (board, pdf) in pairs() {
        let b = freebv_formats::load_path(&board).unwrap().board;
        let doc = Document::open(&pdf).unwrap();
        assert!(!doc.pages.is_empty());
        let ix = doc.text_index().unwrap();
        assert!(ix.word_count() > 20, "{}", pdf.display());
        let opts = SearchOptions::default();
        let names: Vec<&str> = b
            .parts
            .iter()
            .map(|p| p.name.as_str())
            .filter(|n| !n.is_empty() && !n.contains('*'))
            .collect();
        let found: Vec<&str> = names
            .iter()
            .copied()
            .filter(|n| !search(&ix, n, &opts).hits.is_empty())
            .collect();
        eprintln!(
            "{}: {} of {} parts found",
            pdf.display(),
            found.len(),
            names.len()
        );
        // Every reference designator in these projects is printed in the
        // schematic (KiCad's `REF**` mounting holes are left out above);
        // allow a little slack for odd parts like logos.
        assert!(
            found.len() * 10 >= names.len() * 8,
            "{}: only {} of {} parts found",
            pdf.display(),
            found.len(),
            names.len()
        );
        // Hit boxes lie on the page and around real text.
        let page = doc.pages[0].rect();
        for h in search(&ix, found[0], &opts).hits {
            assert!(h.rect.width() > 0.0 && h.rect.height() > 0.0);
            assert!(page.expand(1.0).intersect(&h.rect) == Some(h.rect));
        }
    }
}

#[test]
fn nets_are_found_too() {
    if !engine_or_skip() {
        return;
    }
    for (board, pdf) in pairs() {
        let b = freebv_formats::load_path(&board).unwrap().board;
        let ix = Document::open(&pdf).unwrap().text_index().unwrap();
        // Power nets are labelled in both schematics.
        let named: Vec<&str> = b
            .nets
            .iter()
            .map(|n| n.name.as_str())
            .filter(|n| {
                n.contains("GND") || n.contains("VDD") || n.contains("3V3") || n.contains("3.3V")
            })
            .collect();
        assert!(!named.is_empty(), "{}", board.display());
        let any = named
            .iter()
            .any(|n| !search(&ix, n, &SearchOptions::default()).hits.is_empty());
        assert!(any, "{}: none of {named:?} found", pdf.display());
    }
}

#[test]
fn renders_pages_and_regions() {
    if !engine_or_skip() {
        return;
    }
    let Some((_, pdf)) = pairs().into_iter().next() else {
        return;
    };
    let doc = Document::open(&pdf).unwrap();
    let size = doc.pages[0];
    let (img, region) = doc.render_page(0, 800, RenderOptions::default()).unwrap();
    assert_eq!(img.width.max(img.height), 800);
    assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize);
    assert!((region.width() - size.width).abs() < 2.0);
    let dark = img.rgba.chunks(4).filter(|p| p[0] < 100).count();
    let total = (img.width * img.height) as usize;
    assert!(dark > total / 500, "page looks blank");
    assert!(dark < total / 2, "page looks black");
    assert!(img.rgba.chunks(4).all(|p| p[3] == 255));

    // Invert turns the paper black.
    let inv = RenderOptions {
        invert: true,
        antialias: false,
    };
    let (img2, _) = doc.render_page(0, 800, inv).unwrap();
    let light = img2.rgba.chunks(4).filter(|p| p[0] > 155).count();
    assert!(light < total / 2);

    // A region renders at the asked scale, and matches the same spot of
    // the full page.
    let r = PRect::new(
        size.width * 0.25,
        size.height * 0.25,
        size.width * 0.75,
        size.height * 0.75,
    );
    let scale = 800.0 / size.width.max(size.height);
    let (part, got) = doc.render(0, r, scale, RenderOptions::default()).unwrap();
    assert!((got.x0 - r.x0).abs() < 0.01);
    assert_eq!(part.width, (r.width() * scale).ceil() as u32);
    let mut diff = 0u64;
    let mut n = 0u64;
    for y in (0..part.height).step_by(7) {
        for x in (0..part.width).step_by(7) {
            let fx = x + (r.x0 * scale).round() as u32;
            let fy = y + (r.y0 * scale).round() as u32;
            if fx >= img.width || fy >= img.height {
                continue;
            }
            let a = part.rgba[((y * part.width + x) * 4) as usize] as i32;
            let b = img.rgba[((fy * img.width + fx) * 4) as usize] as i32;
            diff += (a - b).unsigned_abs() as u64;
            n += 1;
        }
    }
    assert!(
        diff / n.max(1) < 12,
        "region differs from the page: {}",
        diff / n.max(1)
    );
    // A region outside the page is an error, not a crash.
    assert!(doc
        .render(
            0,
            PRect::new(-100.0, -100.0, -10.0, -10.0),
            1.0,
            RenderOptions::default()
        )
        .is_err());
}

#[test]
fn worker_opens_renders_and_indexes() {
    use freebv_pdf::worker::{Event, RenderKind, RenderRequest, Worker};
    if !engine_or_skip() {
        return;
    }
    let Some((_, pdf)) = pairs().into_iter().next() else {
        return;
    };
    let w = Worker::open(pdf, || {});
    w.request(RenderRequest {
        id: 1,
        kind: RenderKind::Preview,
        page: 0,
        region: PRect::default(),
        scale: 1.0,
        max_side: 400,
        opts: RenderOptions::default(),
    });
    let (mut opened, mut text, mut rendered) = (false, false, false);
    let t0 = std::time::Instant::now();
    while !(opened && text && rendered) && t0.elapsed().as_secs() < 30 {
        for e in w.poll() {
            match e {
                Event::Opened { pages } => opened = !pages.is_empty(),
                Event::TextReady(ix) => text = ix.word_count() > 0,
                Event::Rendered { request, image, .. } => {
                    assert_eq!(request.id, 1);
                    rendered = image.width.max(image.height) == 400;
                }
                Event::TextProgress(..) => {}
                Event::Failed(e) => panic!("{e}"),
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(opened && text && rendered);
}

#[test]
fn part_find_over_the_fixture_folder() {
    use freebv_pdf::partfind::{PartFind, PartFindEvent, PartFindQuery};
    if !engine_or_skip() {
        return;
    }
    if pairs().is_empty() {
        return;
    }
    // `R2` with its value next to it, in the ALTIMET02 schematic.
    let q = PartFindQuery {
        terms: vec!["R2".into(), "5k1".into()],
        radius: 30.0,
        mode: freebv_pdf::MatchMode::Whole,
        case_sensitive: false,
    };
    let pf = PartFind::start(fixtures(), 2, q, || {});
    let mut hits = Vec::new();
    let t0 = std::time::Instant::now();
    'wait: while t0.elapsed().as_secs() < 60 {
        for e in pf.poll() {
            match e {
                PartFindEvent::Hit(h) => hits.push(h),
                PartFindEvent::Finished { cancelled } => {
                    assert!(!cancelled);
                    break 'wait;
                }
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        hits.iter()
            .any(|h| h.path.to_string_lossy().contains("ALTIMET02")),
        "{hits:?}"
    );
}

/// Zoomed-in views render a small region at a high scale. It must show that
/// region, not the page's top left corner (which left the view blank).
#[test]
fn zoomed_regions_show_their_own_part_of_the_page() {
    if !engine_or_skip() {
        return;
    }
    for (_, pdf) in pairs() {
        let doc = Document::open(&pdf).unwrap();
        let size = doc.pages[0];
        let text = doc.page_text(0).unwrap();
        // A word away from the top left corner.
        let w = text
            .words
            .iter()
            .find(|w| w.rect.x0 > size.width * 0.3 && w.rect.y0 > size.height * 0.3)
            .expect("a word in the middle of the page");
        let (cx, cy) = ((w.rect.x0 + w.rect.x1) / 2.0, (w.rect.y0 + w.rect.y1) / 2.0);
        // Whole points, so the region starts on a whole pixel at both scales.
        let (x0, y0) = ((cx - 20.0).floor(), (cy - 20.0).floor());
        let r = PRect::new(x0, y0, x0 + 40.0, y0 + 40.0);
        for scale in [2.0f32, 6.0] {
            let (full, _) = doc
                .render(0, size.rect(), scale, RenderOptions::default())
                .unwrap();
            let (part, got) = doc.render(0, r, scale, RenderOptions::default()).unwrap();
            // Compare ink (any channel dark) pixel by pixel. Anti-aliasing
            // differs a little between platforms, so allow some edge pixels.
            let ink = |img: &freebv_pdf::Image, x: u32, y: u32| {
                let i = ((y * img.width + x) * 4) as usize;
                img.rgba[i..i + 3].iter().any(|&c| c < 128)
            };
            let (mut page_ink, mut mismatched) = (0u64, 0u64);
            for y in 0..part.height {
                for x in 0..part.width {
                    let fx = x + (got.x0 * scale).round() as u32;
                    let fy = y + (got.y0 * scale).round() as u32;
                    if fx >= full.width || fy >= full.height {
                        continue;
                    }
                    let b = ink(&full, fx, fy);
                    page_ink += b as u64;
                    mismatched += (ink(&part, x, y) != b) as u64;
                }
            }
            let name = pdf.display();
            assert!(page_ink > 0, "{name}: no ink around {:?}", w.text);
            assert!(
                mismatched <= page_ink / 4,
                "{name}: region at scale {scale} differs from the page: \
                 {mismatched} of {page_ink} ink pixels"
            );
        }
    }
}
