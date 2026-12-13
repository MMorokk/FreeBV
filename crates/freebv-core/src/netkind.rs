//! What a net probably carries, guessed from its name.
//!
//! Boardview files say nothing about a net's role, so this reads the name
//! the way a technician would: `PP3V3_S5` and `VDD_CORE` are power rails,
//! `SPI_CLK` and `XTAL_IN` clocks, `SYS_RST_L` a reset. It is a guess and
//! the viewer says so; anything it cannot place is a plain signal.

use crate::{is_ground_name, is_nc_name};

/// The role a net name suggests. See [`net_kind`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub enum NetKind {
    Ground,
    NotConnected,
    Power,
    Clock,
    Reset,
    #[default]
    Signal,
}

impl NetKind {
    /// A short lower-case label, for the viewer and plugins.
    pub fn label(self) -> &'static str {
        match self {
            NetKind::Ground => "ground",
            NetKind::NotConnected => "not connected",
            NetKind::Power => "power rail",
            NetKind::Clock => "clock",
            NetKind::Reset => "reset",
            NetKind::Signal => "signal",
        }
    }
}

/// Guesses a net's role from its name.
pub fn net_kind(name: &str) -> NetKind {
    if is_ground_name(name) {
        return NetKind::Ground;
    }
    if is_nc_name(name) {
        return NetKind::NotConnected;
    }
    let upper = name.to_ascii_uppercase();
    let tokens: Vec<&str> = upper
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '+')
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.iter().any(|t| is_reset(t)) {
        NetKind::Reset
    } else if tokens.iter().any(|t| is_clock(t)) {
        NetKind::Clock
    } else if tokens.first().is_some_and(|t| is_power(t)) || is_dotted_voltage(&upper) {
        NetKind::Power
    } else {
        NetKind::Signal
    }
}

fn is_reset(t: &str) -> bool {
    let t = t.trim_start_matches('N');
    matches!(
        t,
        "RST" | "RESET" | "RSTB" | "RESETB" | "RSTN" | "RESETN" | "POR" | "PERST"
    ) || (t.len() > 3
        && (t.ends_with("RST") || t.starts_with("RST"))
        && !["FIRST", "BURST", "WORST"].iter().any(|w| t.ends_with(w)))
        || t.ends_with("RESET")
}

fn is_clock(t: &str) -> bool {
    matches!(
        t,
        "SCK"
            | "SCL"
            | "SCLK"
            | "MCLK"
            | "BCLK"
            | "LRCLK"
            | "XTAL"
            | "XIN"
            | "XOUT"
            | "OSC"
            | "OSCIN"
            | "OSCOUT"
            | "XTALIN"
            | "XTALOUT"
            | "XI"
            | "XO"
    ) || t.starts_with("CLK")
        || t.ends_with("CLK")
        || (t.starts_with("XTAL") && t[4..].chars().all(|c| c.is_ascii_digit()))
        || (t.starts_with("OSC") && t[3..].chars().all(|c| c.is_ascii_digit()))
}

/// Power rail names: `VCC`, `VDD*`, `AVDD`, `VBAT`, `VBUS`, `VIN`, `VSYS`,
/// and voltages such as `3V3`, `+5V`, `1V8`, `12V`, `P3V3`, `PP1V8`, `V3P3`.
fn is_power(t: &str) -> bool {
    if t.contains("VCC") || t.contains("VDD") {
        return true;
    }
    for p in ["VBAT", "VBUS", "VSYS", "VIN", "VMAIN", "VSUP"] {
        if let Some(rest) = t.strip_prefix(p) {
            if rest.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    is_voltage(t.trim_start_matches('+').trim_start_matches('P'))
        || is_voltage(t.trim_start_matches('+'))
        || t.strip_prefix('V').is_some_and(is_p_voltage)
}

/// Names that start with a voltage written with a dot: `+3.3V`, `1.8V_AON`.
fn is_dotted_voltage(upper: &str) -> bool {
    let head = upper.split(['_', '-', '/', ' ']).next().unwrap_or_default();
    let head = head.trim_start_matches('+');
    let Some(num) = head.strip_suffix('V') else {
        return false;
    };
    let mut parts = num.splitn(2, '.');
    let a = parts.next().unwrap_or_default();
    let b = parts.next().unwrap_or("0");
    !a.is_empty()
        && a.len() <= 3
        && a.chars().all(|c| c.is_ascii_digit())
        && !b.is_empty()
        && b.chars().all(|c| c.is_ascii_digit())
}

/// `3V3`, `5V`, `1V05`, `12V`.
fn is_voltage(t: &str) -> bool {
    let Some((a, b)) = t.split_once('V') else {
        return false;
    };
    !a.is_empty()
        && a.len() <= 3
        && a.chars().all(|c| c.is_ascii_digit())
        && b.len() <= 3
        && b.chars().all(|c| c.is_ascii_digit())
}

/// `3P3`, `1P8` (after a leading `V`).
fn is_p_voltage(t: &str) -> bool {
    let Some((a, b)) = t.split_once('P') else {
        return false;
    };
    !a.is_empty()
        && a.len() <= 2
        && a.chars().all(|c| c.is_ascii_digit())
        && !b.is_empty()
        && b.len() <= 3
        && b.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses() {
        use NetKind::*;
        for (name, kind) in [
            ("GND", Ground),
            ("NC_U1_3", NotConnected),
            ("PP3V3_S5", Power),
            ("PP1V8_SLPS2R", Power),
            ("+5V", Power),
            ("3V3", Power),
            ("+3.3V", Power),
            ("1.8V_AON", Power),
            ("SPI_BURST", Signal),
            ("VDD_CORE", Power),
            ("AVDD", Power),
            ("VCCIO_1", Power),
            ("VBAT", Power),
            ("VBUS", Power),
            ("VIN", Power),
            ("V3P3", Power),
            ("P5V", Power),
            ("12V", Power),
            ("SPI_CLK", Clock),
            ("I2C0_SCL", Clock),
            ("XTAL_IN", Clock),
            ("SYS_CLK_24M", Clock),
            ("XTAL1", Clock),
            ("SYS_RST_L", Reset),
            ("NRST", Reset),
            ("PCIE_PERST_N", Reset),
            ("RESET", Reset),
            ("CPU_RESET", Reset),
            ("I2C0_SDA", Signal),
            ("USB_DP", Signal),
            ("PWR_EN", Signal),
            ("VIDEO_OUT", Signal),
            ("VSYNC", Signal),
            ("/QUAD_SPI.SCK", Clock),
            ("Net-(R5-Pad1)", Signal),
            ("FIRST_BOOT", Signal),
        ] {
            assert_eq!(net_kind(name), kind, "{name}");
        }
    }
}
