//! The probes' targets and figures: the round trip and the loss of the
//! last pings.

use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::time::Duration;

use serde_json::{Map, Value, json};

/// The public resolvers the internet probe pings, from two operators: one
/// operator's incident does not read as an outage.
pub const INTERNET: [Ipv4Addr; 2] = [Ipv4Addr::new(9, 9, 9, 9), Ipv4Addr::new(1, 1, 1, 1)];

/// The samples a probe's figures cover: 30 s at one sample every 2 s.
const WINDOW: usize = 15;

/// The last samples of a probe: the fastest answer of each, or `None`.
#[derive(Debug, Default)]
pub struct Window {
    samples: VecDeque<Option<Duration>>,
}

impl Window {
    pub fn push(&mut self, sample: Option<Duration>) {
        if self.samples.len() == WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// `rtt_ms`, the median of the answered samples, and `loss`, the share of
    /// samples with no answer, in percent. Empty before the first sample.
    pub fn figures(&self) -> Map<String, Value> {
        let mut figures = Map::new();
        if self.samples.is_empty() {
            return figures;
        }
        let mut answered: Vec<Duration> = self.samples.iter().flatten().copied().collect();
        answered.sort();
        if !answered.is_empty() {
            let mid = answered.len() / 2;
            let median = if answered.len().is_multiple_of(2) {
                (answered[mid - 1] + answered[mid]) / 2
            } else {
                answered[mid]
            };
            figures.insert(
                "rtt_ms".into(),
                json!((median.as_secs_f64() * 1000.0).round() as i64),
            );
        }
        let lost = self.samples.len() - answered.len();
        let loss = (lost as f64 * 100.0 / self.samples.len() as f64).round() as i64;
        figures.insert("loss".into(), json!(loss));
        figures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_are_the_median_and_the_loss() {
        let mut window = Window::default();
        assert!(window.figures().is_empty());
        for ms in [Some(10), None, Some(30), Some(20)] {
            window.push(ms.map(Duration::from_millis));
        }
        assert_eq!(
            Value::Object(window.figures()),
            json!({ "rtt_ms": 20, "loss": 25 })
        );
        window.push(Some(Duration::from_micros(900)));
        // 0.9, 10, 20, 30: (10 + 20) / 2.
        assert_eq!(
            Value::Object(window.figures()),
            json!({ "rtt_ms": 15, "loss": 20 })
        );
    }

    #[test]
    fn no_answer_has_no_rtt() {
        let mut window = Window::default();
        window.push(None);
        assert_eq!(Value::Object(window.figures()), json!({ "loss": 100 }));
    }

    #[test]
    fn the_window_keeps_the_last_30_seconds() {
        let mut window = Window::default();
        window.push(None);
        for _ in 0..WINDOW {
            window.push(Some(Duration::from_millis(5)));
        }
        assert_eq!(
            Value::Object(window.figures()),
            json!({ "rtt_ms": 5, "loss": 0 })
        );
    }
}
