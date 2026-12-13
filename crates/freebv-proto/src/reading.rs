//! Meter readings, their context, and reading sets.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Id, Meta, Record, Target};

/// What a reading measures. Values are in the SI unit: volts, ohms,
/// farads, amperes, hertz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quantity {
    /// Diode-mode drop in volts; see [`Lead`] for which lead is on ground.
    Diode,
    Voltage,
    Resistance,
    Capacitance,
    Current,
    Frequency,
    /// Continuity or short test, in ohms (`OL` when open).
    Continuity,
}

impl Quantity {
    pub const ALL: [Quantity; 7] = [
        Quantity::Diode,
        Quantity::Voltage,
        Quantity::Resistance,
        Quantity::Capacitance,
        Quantity::Current,
        Quantity::Frequency,
        Quantity::Continuity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Quantity::Diode => "Diode",
            Quantity::Voltage => "Voltage",
            Quantity::Resistance => "Resistance",
            Quantity::Capacitance => "Capacitance",
            Quantity::Current => "Current",
            Quantity::Frequency => "Frequency",
            Quantity::Continuity => "Continuity",
        }
    }

    /// One letter for labels on the board.
    pub fn letter(self) -> char {
        match self {
            Quantity::Diode => 'D',
            Quantity::Voltage => 'V',
            Quantity::Resistance => 'R',
            Quantity::Capacitance => 'C',
            Quantity::Current => 'A',
            Quantity::Frequency => 'F',
            Quantity::Continuity => 'S',
        }
    }

    /// The SI unit symbol.
    pub fn unit(self) -> &'static str {
        match self {
            Quantity::Diode | Quantity::Voltage => "V",
            Quantity::Resistance | Quantity::Continuity => "Ω",
            Quantity::Capacitance => "F",
            Quantity::Current => "A",
            Quantity::Frequency => "Hz",
        }
    }

    /// An example value for an empty input box.
    pub fn hint(self) -> &'static str {
        match self {
            Quantity::Diode => "0.45",
            Quantity::Voltage => "3.3",
            Quantity::Resistance => "1k, OL",
            Quantity::Capacitance => "10u",
            Quantity::Current => "120m",
            Quantity::Frequency => "24M",
            Quantity::Continuity => "0.4, OL",
        }
    }

    /// True when a typed unit hint fits this quantity (`V` fits diode and
    /// voltage, `Ω` fits resistance and continuity).
    pub fn accepts(self, hint: Option<Quantity>) -> bool {
        match hint {
            None => true,
            Some(h) => h.unit() == self.unit(),
        }
    }

    /// Formats a value: `452 mV`, `1.20 kΩ`, `10.0 µF`, `OL` for infinity.
    pub fn format(self, value: f64) -> String {
        if value.is_infinite() {
            return "OL".into();
        }
        if value.is_nan() {
            return "?".into();
        }
        match self {
            Quantity::Diode | Quantity::Voltage => {
                if value.abs() < 1.0 && value != 0.0 {
                    format!("{:.0} mV", value * 1000.0)
                } else {
                    format!("{value:.3} V")
                }
            }
            _ => si(value, self.unit()),
        }
    }
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// `value` with an SI prefix and three significant digits.
fn si(value: f64, unit: &str) -> String {
    const PREFIXES: [(f64, &str); 9] = [
        (1e9, "G"),
        (1e6, "M"),
        (1e3, "k"),
        (1.0, ""),
        (1e-3, "m"),
        (1e-6, "µ"),
        (1e-9, "n"),
        (1e-12, "p"),
        (1e-15, "f"),
    ];
    let a = value.abs();
    let (scale, p) = if a == 0.0 {
        (1.0, "")
    } else {
        PREFIXES
            .iter()
            .copied()
            .find(|&(s, _)| a >= s * 0.9995)
            .unwrap_or((1e-15, "f"))
    };
    let v = value / scale;
    let digits = if v.abs() >= 99.95 {
        0
    } else if v.abs() >= 9.995 {
        1
    } else {
        2
    };
    format!("{v:.digits$} {p}{unit}")
}

/// Parses a reading typed by hand or written by a meter program: `0.452`,
/// `452mV`, `3.3 V`, `1.2k`, `47 Ω`, `10 kohm`, `10uF`, `120 mA`,
/// `24MHz`, `OL`. Returns the value in SI units and the quantity the unit
/// suggests (a volt reading could be diode mode, so `V` gives `Voltage`
/// only as a hint). Open circuit is infinity.
pub fn parse_reading(text: &str) -> Option<(f64, Option<Quantity>)> {
    let t = text.trim();
    let upper = t.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "OL" | "O.L" | "O.L." | "OPEN" | "OVER" | "-OL"
    ) {
        return Some((f64::INFINITY, None));
    }
    let num_end = t
        .char_indices()
        .find(|&(i, c)| {
            !(c.is_ascii_digit()
                || c == '.'
                || ((c == '-' || c == '+') && (i == 0 || t[..i].ends_with(['e', 'E'])))
                || ((c == 'e' || c == 'E')
                    && i > 0
                    && t[i + 1..].starts_with(|n: char| n.is_ascii_digit() || n == '-')))
        })
        .map_or(t.len(), |(i, _)| i);
    let value: f64 = t[..num_end].parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let unit = t[num_end..].trim();
    if let Some(q) = unit_of(unit) {
        return Some((value, q));
    }
    // A prefix letter, then nothing or a unit.
    let mut chars = unit.chars();
    let mult = match chars.next()? {
        'p' => 1e-12,
        'n' => 1e-9,
        'u' | 'µ' | 'μ' => 1e-6,
        'm' => 1e-3,
        'k' | 'K' => 1e3,
        'M' => 1e6,
        'G' => 1e9,
        _ => return None,
    };
    let q = unit_of(chars.as_str())?;
    Some((value * mult, q))
}

/// `Some(hint)` when `unit` is a unit without prefix (or empty).
fn unit_of(unit: &str) -> Option<Option<Quantity>> {
    let u = unit.to_lowercase();
    Some(if u.is_empty() || u == "dc" {
        None
    } else if u.starts_with('v') && u[1..].chars().all(|c| "dcac".contains(c)) {
        Some(Quantity::Voltage)
    } else if matches!(u.as_str(), "ω" | "\u{2126}" | "ohm" | "ohms" | "r") {
        Some(Quantity::Resistance)
    } else if u == "f" {
        Some(Quantity::Capacitance)
    } else if matches!(u.as_str(), "a" | "adc" | "aac" | "amp" | "amps") {
        Some(Quantity::Current)
    } else if u == "hz" {
        Some(Quantity::Frequency)
    } else {
        return None;
    })
}

/// The board's power state when a reading was taken.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PowerState {
    Off,
    Standby,
    On,
    /// Any other state, such as `S3` or `charger only`.
    Custom(String),
}

impl PowerState {
    pub const COMMON: [PowerState; 3] = [PowerState::Off, PowerState::Standby, PowerState::On];

    pub fn label(&self) -> &str {
        match self {
            PowerState::Off => "Off",
            PowerState::Standby => "Standby",
            PowerState::On => "On",
            PowerState::Custom(s) => s,
        }
    }

    /// Parses a label; unknown text becomes [`PowerState::Custom`] (at
    /// most 40 characters), blank gives `None`.
    pub fn parse(s: &str) -> Option<PowerState> {
        let s = s.trim();
        Some(match s.to_ascii_lowercase().as_str() {
            "" => return None,
            "off" => PowerState::Off,
            "standby" => PowerState::Standby,
            "on" => PowerState::On,
            _ => PowerState::Custom(s.chars().take(40).collect()),
        })
    }
}

impl fmt::Display for PowerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl Serialize for PowerState {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            PowerState::Off => s.serialize_str("off"),
            PowerState::Standby => s.serialize_str("standby"),
            PowerState::On => s.serialize_str("on"),
            PowerState::Custom(c) => s.serialize_str(c),
        }
    }
}

impl<'de> Deserialize<'de> for PowerState {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<PowerState, D::Error> {
        let s = String::deserialize(d)?;
        PowerState::parse(&s).ok_or_else(|| serde::de::Error::custom("empty power state"))
    }
}

/// Which meter lead is on ground in diode mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lead {
    /// The usual way: red on ground, black on the net.
    #[default]
    RedOnGround,
    BlackOnGround,
}

impl Lead {
    pub fn label(self) -> &'static str {
        match self {
            Lead::RedOnGround => "red on ground",
            Lead::BlackOnGround => "black on ground",
        }
    }

    fn is_default(&self) -> bool {
        *self == Lead::RedOnGround
    }
}

/// Where a reading came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Typed by hand.
    #[default]
    Manual,
    /// Taken from the meter link.
    Meter,
    /// Brought in from a pack or a server.
    Import,
    #[serde(other)]
    Other,
}

/// One reading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub id: Id,
    /// The [`ReadingSet`] it belongs to.
    pub set: Id,
    pub target: Target,
    pub quantity: Quantity,
    /// SI units; infinity for an open circuit (`OL`).
    #[serde(with = "ol_float")]
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<PowerState>,
    /// Only meaningful for diode readings.
    #[serde(default, skip_serializing_if = "Lead::is_default")]
    pub lead: Lead,
    /// The meter's name or model.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub meter: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(default)]
    pub source: Source,
    #[serde(flatten)]
    pub meta: Meta,
}

impl Reading {
    pub fn new(set: Id, target: Target, quantity: Quantity, value: f64) -> Reading {
        Reading {
            id: Id::new(),
            set,
            target,
            quantity,
            value,
            state: None,
            lead: Lead::default(),
            meter: String::new(),
            note: String::new(),
            source: Source::Manual,
            meta: Meta::now(),
        }
    }

    /// True when two readings measure the same thing the same way (same
    /// target, quantity, power state and lead), so they can be compared.
    pub fn same_kind(&self, other: &Reading) -> bool {
        self.target == other.target
            && self.quantity == other.quantity
            && self.state == other.state
            && (self.quantity != Quantity::Diode || self.lead == other.lead)
    }

    /// `D 452 mV`, with the state when there is one: `V 3.300 V (standby)`.
    pub fn short_label(&self) -> String {
        let mut s = format!(
            "{} {}",
            self.quantity.letter(),
            self.quantity.format(self.value)
        );
        if let Some(st) = &self.state {
            s.push_str(&format!(" ({})", st.label().to_lowercase()));
        }
        s
    }
}

impl Record for Reading {
    fn id(&self) -> Id {
        self.id
    }
    fn meta(&self) -> &Meta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut Meta {
        &mut self.meta
    }
}

/// How far a reading is from a reference, for colouring the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Deviation {
    /// Within 10%.
    Good,
    /// 10 to 30% off.
    Off,
    /// Over 30% off, or open where the reference is not (or the other
    /// way round).
    Bad,
}

/// How far off a reading may be: up to `good` (a fraction, 0.10 = 10%) is
/// [`Deviation::Good`], up to `off` is [`Deviation::Off`], beyond is
/// [`Deviation::Bad`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Tolerance {
    pub good: f64,
    pub off: f64,
}

impl Default for Tolerance {
    fn default() -> Self {
        Tolerance {
            good: 0.10,
            off: 0.30,
        }
    }
}

/// Compares `value` with `reference` with the default 10% / 30%
/// [`Tolerance`]. See [`deviation_within`].
pub fn deviation(quantity: Quantity, value: f64, reference: f64) -> (Deviation, Option<f64>) {
    deviation_within(quantity, value, reference, Tolerance::default())
}

/// Compares `value` with `reference`. Both open (`OL`) is good; one open
/// is bad. Values very near zero are compared with a small absolute
/// tolerance, so 0.002 V against 0.000 V is not 100% off.
pub fn deviation_within(
    quantity: Quantity,
    value: f64,
    reference: f64,
    tol: Tolerance,
) -> (Deviation, Option<f64>) {
    match (value.is_infinite(), reference.is_infinite()) {
        (true, true) => return (Deviation::Good, Some(0.0)),
        (true, false) | (false, true) => return (Deviation::Bad, None),
        _ => {}
    }
    let floor = match quantity {
        Quantity::Diode | Quantity::Voltage => 0.01,
        Quantity::Resistance | Quantity::Continuity => 1.0,
        Quantity::Capacitance => 1e-12,
        Quantity::Current => 1e-4,
        Quantity::Frequency => 1.0,
    };
    let diff = value - reference;
    let rel = diff / reference.abs().max(floor);
    let d = rel.abs();
    let dev = if d <= tol.good || diff.abs() <= floor {
        Deviation::Good
    } else if d <= tol.off.max(tol.good) {
        Deviation::Off
    } else {
        Deviation::Bad
    };
    (dev, Some(rel))
}

/// What a reading set is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SetKind {
    /// Values from a working board, to compare against.
    Reference,
    /// Values from a board being repaired.
    #[default]
    Repair,
}

/// A named group of readings: "Known-good", "Job 41 before".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadingSet {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub kind: SetKind,
    /// The local repair job it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(flatten)]
    pub meta: Meta,
}

impl ReadingSet {
    pub fn new(name: &str, kind: SetKind) -> ReadingSet {
        ReadingSet {
            id: Id::new(),
            name: name.trim().chars().take(120).collect(),
            kind,
            job: None,
            description: String::new(),
            meta: Meta::now(),
        }
    }
}

impl Record for ReadingSet {
    fn id(&self) -> Id {
        self.id
    }
    fn meta(&self) -> &Meta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut Meta {
        &mut self.meta
    }
}

/// JSON has no infinity: open circuit is the string "OL".
mod ol_float {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
        if v.is_finite() {
            s.serialize_f64(*v)
        } else {
            s.serialize_str("OL")
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum V {
            N(f64),
            S(String),
        }
        match V::deserialize(d)? {
            V::N(n) => Ok(n),
            V::S(s) if s.eq_ignore_ascii_case("OL") => Ok(f64::INFINITY),
            V::S(_) => Err(serde::de::Error::custom("a number or \"OL\"")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(Quantity::Diode.format(0.452), "452 mV");
        assert_eq!(Quantity::Voltage.format(19.8), "19.800 V");
        assert_eq!(Quantity::Resistance.format(1200.0), "1.20 kΩ");
        assert_eq!(Quantity::Resistance.format(47.0), "47.0 Ω");
        assert_eq!(Quantity::Resistance.format(f64::INFINITY), "OL");
        assert_eq!(Quantity::Capacitance.format(10e-6), "10.0 µF");
        assert_eq!(Quantity::Capacitance.format(100e-9), "100 nF");
        assert_eq!(Quantity::Current.format(0.12), "120 mA");
        assert_eq!(Quantity::Frequency.format(24e6), "24.0 MHz");
        assert_eq!(Quantity::Continuity.format(0.4), "400 mΩ");
        assert_eq!(Quantity::Current.format(0.0), "0.00 A");
        assert_eq!(Quantity::Resistance.format(999.99), "1.00 kΩ");
    }

    #[test]
    fn parses() {
        let v = Some(Quantity::Voltage);
        let r = Some(Quantity::Resistance);
        let close = |s: &str, want: f64, q: Option<Quantity>| {
            let (got, gq) = parse_reading(s).unwrap_or_else(|| panic!("{s}"));
            assert!((got - want).abs() <= want.abs() * 1e-12, "{s}: {got}");
            assert_eq!(gq, q, "{s}");
        };
        close("0.452", 0.452, None);
        close(" 452mV ", 0.452, v);
        close("3.3 V", 3.3, v);
        close("3.3VDC", 3.3, v);
        close("1.2k", 1200.0, None);
        close("47 Ω", 47.0, r);
        close("47 Ω", 47.0, r);
        close("10 kohm", 10_000.0, r);
        close("2.2MΩ", 2_200_000.0, r);
        close("1 mohm", 0.001, r);
        close("-0.5 V", -0.5, v);
        close("10uF", 10e-6, Some(Quantity::Capacitance));
        close("100 nF", 100e-9, Some(Quantity::Capacitance));
        close("22p", 22e-12, None);
        close("120 mA", 0.12, Some(Quantity::Current));
        close("1.5A", 1.5, Some(Quantity::Current));
        close("24MHz", 24e6, Some(Quantity::Frequency));
        close("32.768 kHz", 32_768.0, Some(Quantity::Frequency));
        close("1e-3", 1e-3, None);
        close("1.2m", 1.2e-3, None);
        assert!(parse_reading("OL").unwrap().0.is_infinite());
        assert!(parse_reading("o.l").unwrap().0.is_infinite());
        for bad in [
            "abc", "3.3 X", "", "1e", "kΩ", "1 kk", "NaN", "inf", "1e999",
        ] {
            assert_eq!(parse_reading(bad), None, "{bad}");
        }
    }

    #[test]
    fn accepts() {
        assert!(Quantity::Diode.accepts(Some(Quantity::Voltage)));
        assert!(!Quantity::Diode.accepts(Some(Quantity::Resistance)));
        assert!(Quantity::Continuity.accepts(Some(Quantity::Resistance)));
        assert!(Quantity::Frequency.accepts(None));
    }

    #[test]
    fn deviations() {
        use Deviation::*;
        let q = Quantity::Diode;
        assert_eq!(deviation(q, 0.412, 0.418).0, Good);
        assert_eq!(deviation(q, 0.538, 0.45).0, Off);
        assert_eq!(deviation(q, 0.003, 0.45).0, Bad);
        assert_eq!(deviation(q, f64::INFINITY, 0.45).0, Bad);
        assert_eq!(deviation(q, f64::INFINITY, f64::INFINITY).0, Good);
        assert_eq!(deviation(Quantity::Voltage, 0.002, 0.0).0, Good);
        let (_, rel) = deviation(q, 0.4, 0.5);
        assert!((rel.unwrap() + 0.2).abs() < 1e-9);
        // A tighter tolerance: 5% good, 15% off.
        let tight = Tolerance {
            good: 0.05,
            off: 0.15,
        };
        assert_eq!(deviation_within(q, 0.47, 0.45, tight).0, Good);
        assert_eq!(deviation_within(q, 0.50, 0.45, tight).0, Off);
        assert_eq!(deviation_within(q, 0.538, 0.45, tight).0, Bad);
    }

    #[test]
    fn power_state_json() {
        let s = |p: PowerState| serde_json::to_string(&p).unwrap();
        assert_eq!(s(PowerState::Standby), "\"standby\"");
        assert_eq!(s(PowerState::Custom("S3".into())), "\"S3\"");
        assert_eq!(
            serde_json::from_str::<PowerState>("\"ON\"").unwrap(),
            PowerState::On
        );
        assert!(serde_json::from_str::<PowerState>("\"\"").is_err());
    }

    #[test]
    fn reading_json() {
        let set = Id::new();
        let mut r = Reading::new(
            set,
            Target::net("PP3V3"),
            Quantity::Resistance,
            f64::INFINITY,
        );
        r.state = Some(PowerState::Off);
        let j = serde_json::to_string(&r).unwrap();
        assert!(
            j.contains(r#""value":"OL""#) && j.contains(r#""state":"off""#),
            "{j}"
        );
        assert!(!j.contains("lead"), "{j}");
        let back: Reading = serde_json::from_str(&j).unwrap();
        assert!(back.value.is_infinite());
        assert_eq!(back.set, set);
        assert!(serde_json::from_str::<Reading>(&j.replace("\"OL\"", "\"x\"")).is_err());
        assert_eq!(r.short_label(), "R OL (off)");
    }
}
