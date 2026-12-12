//! The models FreeBV offers, with what each is for and its list price
//! (used only for the cost estimate shown to the user).

/// A model choice.
#[derive(Debug, PartialEq)]
pub struct Model {
    /// API model id.
    pub id: &'static str,
    pub label: &'static str,
    /// One line for the picker.
    pub purpose: &'static str,
    /// `output_config.effort`.
    pub effort: &'static str,
    /// Ask the API to retry refusals on its recommended fallback model.
    pub server_fallback: bool,
    /// US dollars per million tokens: input, output, cache read, cache write.
    pub price: [f64; 4],
}

/// Offered models; the first is the default.
pub static MODELS: [Model; 3] = [
    Model {
        id: "claude-sonnet-5-5",
        label: "Claude Sonnet 5.5",
        purpose: "Everyday help: good answers at half Opus's price",
        effort: "medium",
        server_fallback: true,
        price: [2.0, 10.0, 0.10, 2.5],
    },
    Model {
        id: "claude-opus-5-5",
        label: "Claude Opus 5.5",
        purpose: "Hard faults: the most thorough, slower, costs the most",
        effort: "medium",
        server_fallback: true,
        price: [4.0, 20.0, 0.20, 5.0],
    },
    Model {
        id: "claude-haiku-5-5",
        label: "Claude Haiku 5.5",
        purpose: "Quick lookups: fast and cheapest",
        effort: "low",
        // Haiku 5.5 has no server-side fallback.
        server_fallback: false,
        price: [0.10, 0.50, 0.01, 0.125],
    },
];

impl Model {
    /// The model with this id, or the default.
    pub fn by_id(id: &str) -> &'static Model {
        MODELS.iter().find(|m| m.id == id).unwrap_or(&MODELS[0])
    }

    /// Estimated cost in US dollars.
    pub fn cost(&self, u: &crate::Usage) -> f64 {
        let [i, o, r, w] = self.price;
        (u.input as f64 * i
            + u.output as f64 * o
            + u.cache_read as f64 * r
            + u.cache_write as f64 * w)
            / 1e6
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_and_cost() {
        assert_eq!(Model::by_id("claude-haiku-5-5").label, "Claude Haiku 5.5");
        assert_eq!(Model::by_id("nope").id, MODELS[0].id);
        let u = crate::Usage {
            input: 1_000_000,
            output: 100_000,
            ..Default::default()
        };
        // Sonnet is the default: Opus costs too much for everyday use.
        assert_eq!(MODELS[0].id, "claude-sonnet-5-5");
        assert!((MODELS[0].cost(&u) - 3.0).abs() < 1e-9);
        assert!((Model::by_id("claude-opus-5-5").cost(&u) - 6.0).abs() < 1e-9);
    }
}
