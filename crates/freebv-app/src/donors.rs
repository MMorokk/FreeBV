//! Donor-board stock: the Donor boards window (a [`Panel`]). Add the open
//! board as a donor, then search every donor for a part by value and
//! package, or for one like the selected part. Taken parts are ticked off.
//!
//! A safety filter holds back parts that should not be swapped from a
//! donor without care: parts on RF nets, on feedback or current-sense
//! nets of a regulator, and in a switching regulator's power stage. It
//! reads real net names only (no guessing from part names) and always
//! says which net made it hold a part back.

use std::path::PathBuf;

use egui::RichText;
use freebv_core::{Board, Part};
use freebv_store::donors::{DonorPart, Donors, Query};

use crate::ext::panels::{Panel, PanelCtx};
use crate::scene::Scene;

/// Splits a net name into upper-case words: `VFB_1V8` gives `VFB`, `1V8`.
fn tokens(net: &str) -> Vec<String> {
    net.to_ascii_uppercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// `word` followed only by digits: `FB`, `FB2`, `LX1`.
fn is_word(t: &str, word: &str) -> bool {
    t.strip_prefix(word)
        .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()))
}

fn is_rf(t: &str) -> bool {
    ["RF", "ANT", "LNA"].iter().any(|w| is_word(t, w)) || t.contains("ANTENNA")
}

fn is_feedback(t: &str) -> bool {
    [
        "FB", "VFB", "COMP", "ISEN", "ISENSE", "SNS", "VSNS", "SENSE", "CSP", "CSN", "ILIM",
    ]
    .iter()
    .any(|w| is_word(t, w))
        || (t.ends_with("FB") && t.len() <= 6)
}

fn is_switch_node(tokens: &[String]) -> bool {
    let strong = [
        "LX", "PHASE", "UGATE", "LGATE", "UG", "LG", "HG", "BOOT", "BST",
    ];
    tokens
        .iter()
        .any(|t| strong.iter().any(|w| is_word(t, w)))
        // `SW` only at the end (`BUCK1_SW`), not in `SW_EN`.
        || tokens.last().is_some_and(|t| is_word(t, "SW"))
}

fn any(test: fn(&str) -> bool) -> impl Fn(&[String]) -> bool {
    move |tokens| tokens.iter().any(|t| test(t))
}

type Check = Box<dyn Fn(&[String]) -> bool>;

/// Why a part should not come from a donor, from the nets on its pins.
pub fn risk(board: &Board, part: &Part) -> Option<String> {
    let checks: [(Check, &str); 3] = [
        (Box::new(any(is_rf)), "on an RF net"),
        (Box::new(any(is_feedback)), "on a feedback or sense net"),
        (
            Box::new(is_switch_node),
            "in a switching regulator's power stage, net",
        ),
    ];
    for (test, why) in &checks {
        for &pin in &part.pins {
            let Some(net) = board.pin(pin).net else {
                continue;
            };
            let name = &board.net(net).name;
            if test(&tokens(name)) {
                return Some(format!("{why} {name}"));
            }
        }
    }
    None
}

/// The parts list kept for a donor.
pub fn index(board: &Board) -> Vec<DonorPart> {
    (board.parts.iter())
        .filter(|p| p.not_fitted().is_none())
        .map(|p| DonorPart {
            name: p.name.clone(),
            value: p.value.clone().filter(|v| !v.trim().is_empty()),
            package: p.package.clone().filter(|v| !v.trim().is_empty()),
            pins: p.pins.len(),
            risk: risk(board, p),
        })
        .collect()
}

/// The query "like this part", or why there is none.
pub fn like(part: &Part) -> Result<Query, String> {
    let missing = match (&part.value, &part.package) {
        (None, None) => "value or package",
        (None, _) => "value",
        (_, None) => "package",
        _ => "",
    };
    if !missing.is_empty() {
        return Err(format!(
            "{} has no {missing} in this file, and a match needs both. Type what you know in the search box instead.",
            part.name
        ));
    }
    Ok(Query::Like {
        value: part.value.clone(),
        package: part.package.clone(),
        pins: part.pins.len(),
    })
}

#[derive(Default)]
pub struct DonorsPanel {
    path: Option<PathBuf>,
    pub donors: Donors,
    loaded: bool,
    name: String,
    words: String,
    query: Query,
    message: Option<String>,
}

impl DonorsPanel {
    pub fn new(path: Option<PathBuf>) -> DonorsPanel {
        DonorsPanel {
            path,
            ..DonorsPanel::default()
        }
    }

    /// Starts with a word search, as if typed.
    #[cfg(test)]
    pub fn with_search(mut self, words: &str) -> DonorsPanel {
        self.words = words.to_string();
        self.query = Query::Words(self.words.clone());
        self
    }

    fn load(&mut self) {
        if !self.loaded {
            self.loaded = true;
            if let Some(p) = &self.path {
                self.donors = Donors::load(p);
            }
        }
    }

    fn save(&mut self) {
        if let Some(p) = &self.path {
            if let Err(e) = self.donors.save(p) {
                self.message = Some(format!("Could not save the donor list: {e}"));
            }
        }
    }

    /// Adds the open board as a donor.
    pub fn add_board(&mut self, scene: &Scene) {
        self.load();
        let name = match self.name.trim() {
            "" => scene.file_name(),
            n => n.to_string(),
        };
        let parts = index(&scene.board);
        let held = parts.iter().filter(|p| p.risk.is_some()).count();
        self.donors.add(&name, Some(&scene.path), parts);
        self.name.clear();
        self.message = Some(format!(
            "Added {name}. {held} parts are held back by the safety filter."
        ));
        self.save();
    }

    fn donors_list(&mut self, ui: &mut egui::Ui, scene: Option<&Scene>) {
        let mut remove = None;
        for d in &self.donors.donors {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&d.name).strong());
                ui.label(
                    RichText::new(format!(
                        "{} parts left, {} taken",
                        d.available(),
                        d.taken.len()
                    ))
                    .weak(),
                );
                if ui.small_button("Remove").clicked() {
                    remove = Some(d.id);
                }
            });
        }
        if let Some(id) = remove {
            self.donors.remove(id);
            self.save();
        }
        let open = scene.is_some_and(|s| {
            (self.donors.donors.iter()).any(|d| d.board.as_deref() == Some(s.path.as_path()))
        });
        if let Some(scene) = scene.filter(|_| !open) {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .hint_text(scene.file_name())
                        .desired_width(180.0),
                );
                if ui
                    .button("Add this board as a donor")
                    .on_hover_text("Keeps a copy of its parts list for searching")
                    .clicked()
                {
                    self.add_board(scene);
                }
            });
        }
    }
}

impl Panel for DonorsPanel {
    fn id(&self) -> &str {
        "donors"
    }
    fn title(&self) -> &str {
        "Donor boards"
    }
    fn default_size(&self) -> Option<egui::Vec2> {
        Some(egui::vec2(460.0, 420.0))
    }

    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut PanelCtx<'_>) {
        self.load();
        if self.donors.donors.is_empty() {
            ui.label(
                RichText::new(
                    "Boards you keep for parts. Open one and add it here; its parts can then be searched by value and package.",
                )
                .weak(),
            );
        }
        self.donors_list(ui, cx.scene);
        ui.separator();
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.words)
                    .hint_text("value or package, e.g. 10uF 0603")
                    .desired_width(220.0),
            );
            if edit.changed() {
                self.query = Query::Words(self.words.clone());
                self.message = None;
            }
            let selected = cx.scene.and_then(|s| {
                let name = cx.selection.parts.first()?;
                let b = &s.board;
                Some(b.part(b.find_part(name)?))
            });
            if ui
                .add_enabled(selected.is_some(), egui::Button::new("Like selected part"))
                .clicked()
            {
                if let Some(p) = selected {
                    match like(p) {
                        Ok(q) => {
                            self.words.clear();
                            self.query = q;
                            self.message = Some(format!(
                                "Parts like {}: {} {}",
                                p.name,
                                p.value.as_deref().unwrap_or(""),
                                p.package.as_deref().unwrap_or("")
                            ));
                        }
                        Err(e) => self.message = Some(e),
                    }
                }
            }
        });
        if let Some(m) = &self.message {
            ui.label(RichText::new(m).small());
        }
        let found = self.donors.search(&self.query);
        let mut set = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            if found.offered.is_empty() && self.query != Query::Empty {
                ui.label(RichText::new("No donor has a matching part left.").weak());
            }
            egui::Grid::new("donor-hits")
                .num_columns(5)
                .striped(true)
                .show(ui, |ui| {
                    for m in found.offered.iter().take(500) {
                        ui.label(&m.donor.name);
                        ui.label(RichText::new(&m.part.name).strong());
                        ui.label(m.part.value.as_deref().unwrap_or("-"));
                        ui.label(m.part.package.as_deref().unwrap_or("-"));
                        if ui
                            .small_button("Mark taken")
                            .on_hover_text("Mark this part as taken off the donor")
                            .clicked()
                        {
                            set = Some((m.donor.id, m.part.name.clone(), true));
                        }
                        ui.end_row();
                    }
                });
            if !found.held_back.is_empty() {
                egui::CollapsingHeader::new(format!(
                    "Held back by the safety filter ({})",
                    found.held_back.len()
                ))
                .id_salt("donor-held-back")
                .show(ui, |ui| {
                    for m in found.held_back.iter().take(200) {
                        ui.label(format!(
                            "{} {}: {}",
                            m.donor.name,
                            m.part.name,
                            m.part.risk.as_deref().unwrap_or("")
                        ));
                    }
                });
            }
            let taken: Vec<(u64, &str, &String)> = (self.donors.donors.iter())
                .flat_map(|d| d.taken.iter().map(|p| (d.id, d.name.as_str(), p)))
                .collect();
            if !taken.is_empty() {
                egui::CollapsingHeader::new(format!("Taken ({})", taken.len()))
                    .id_salt("donor-taken")
                    .show(ui, |ui| {
                        for (id, donor, part) in taken.iter().take(500) {
                            ui.horizontal(|ui| {
                                ui.label(format!("{donor} {part}"));
                                if ui
                                    .small_button("Put back")
                                    .on_hover_text("The part is still on the donor")
                                    .clicked()
                                {
                                    set = Some((*id, part.to_string(), false));
                                }
                            });
                        }
                    });
            }
        });
        if let Some((id, part, taken)) = set {
            self.donors.set_taken(id, &part, taken);
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freebv_core::{BoardBuilder, PartSpec, PinSpec, Point, Side};

    fn board() -> Board {
        let mut b = BoardBuilder::new();
        let mut add = |name: &str, value: &str, nets: [&str; 2]| {
            let mut spec = PartSpec::new(name, Side::Top);
            spec.value = Some(value.into());
            spec.package = Some("0402".into());
            let id = b.add_part(spec);
            for (i, n) in nets.iter().enumerate() {
                b.add_pin(id, PinSpec::at(Point::new(i as f64, 0.0)).net(*n));
            }
        };
        add("R1", "10K", ["PP3V3", "I2C_SDA"]);
        add("R2", "10K", ["VFB_1V8", "GND"]);
        add("C3", "1pF", ["WIFI_ANT0", "GND"]);
        add("L4", "1uH", ["PP1V8", "LX_1V8"]);
        add("R5", "0", ["SWD_CLK", "SW_EN"]);
        b.finish()
    }

    #[test]
    fn safety_filter_reads_net_names() {
        let b = board();
        let parts = index(&b);
        let risk: Vec<Option<&str>> = parts.iter().map(|p| p.risk.as_deref()).collect();
        assert_eq!(risk[0], None);
        assert_eq!(risk[1], Some("on a feedback or sense net VFB_1V8"));
        assert_eq!(risk[2], Some("on an RF net WIFI_ANT0"));
        assert_eq!(
            risk[3],
            Some("in a switching regulator's power stage, net LX_1V8")
        );
        // SWD and SW_EN are not switch nodes.
        assert_eq!(risk[4], None);
    }

    #[test]
    fn like_needs_a_value_and_a_package() {
        let b = board();
        let q = like(&b.parts[0]).unwrap();
        assert_eq!(
            q,
            Query::Like {
                value: Some("10K".into()),
                package: Some("0402".into()),
                pins: 2
            }
        );
        let mut bare = b.parts[0].clone();
        bare.package = None;
        // The search needs both, so one alone could never find anything.
        assert!(like(&bare).unwrap_err().contains("no package"));
        bare.value = None;
        assert!(like(&bare).unwrap_err().contains("no value or package"));
    }
}
