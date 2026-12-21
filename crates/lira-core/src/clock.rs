//! Reloj de la reunión: tiempo real menos pausas. Única fuente de tiempo
//! para notas y temporizador. Los métodos `*_at` reciben `now` para poder testearlos.
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pause {
    /// Momento de la pausa en tiempo de reunión.
    pub at_meeting_sec: f64,
    pub duration_sec: f64,
}

#[derive(Debug, Clone)]
pub struct MeetingClock {
    started_at: Instant,
    paused_total: Duration,
    paused_since: Option<Instant>,
    pauses: Vec<Pause>,
}

impl MeetingClock {
    pub fn start_at(now: Instant) -> Self {
        Self {
            started_at: now,
            paused_total: Duration::ZERO,
            paused_since: None,
            pauses: Vec::new(),
        }
    }

    pub fn start() -> Self {
        Self::start_at(Instant::now())
    }

    pub fn is_paused(&self) -> bool {
        self.paused_since.is_some()
    }

    pub fn now_meeting_at(&self, now: Instant) -> Duration {
        let paused = self.paused_total + self.paused_since.map_or(Duration::ZERO, |p| now - p);
        (now - self.started_at).saturating_sub(paused)
    }

    pub fn now_meeting(&self) -> Duration {
        self.now_meeting_at(Instant::now())
    }

    /// Devuelve `false` si ya estaba en pausa.
    pub fn pause_at(&mut self, now: Instant) -> bool {
        if self.paused_since.is_some() {
            return false;
        }
        self.paused_since = Some(now);
        true
    }

    /// Devuelve `false` si no estaba en pausa.
    pub fn resume_at(&mut self, now: Instant) -> bool {
        let Some(since) = self.paused_since.take() else {
            return false;
        };
        let d = now - since;
        self.pauses.push(Pause {
            at_meeting_sec: self.now_meeting_at(since).as_secs_f64(),
            duration_sec: d.as_secs_f64(),
        });
        self.paused_total += d;
        true
    }

    pub fn pause(&mut self) -> bool {
        self.pause_at(Instant::now())
    }

    pub fn resume(&mut self) -> bool {
        self.resume_at(Instant::now())
    }

    pub fn pauses(&self) -> &[Pause] {
        &self.pauses
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn discounts_pauses() {
        let t0 = Instant::now();
        let mut c = MeetingClock::start_at(t0);
        assert_eq!(c.now_meeting_at(t0 + 60 * S), 60 * S);
        assert!(c.pause_at(t0 + 60 * S));
        assert!(!c.pause_at(t0 + 61 * S));
        // En pausa el reloj no avanza.
        assert_eq!(c.now_meeting_at(t0 + 70 * S), 60 * S);
        assert!(c.resume_at(t0 + 80 * S));
        assert!(!c.resume_at(t0 + 81 * S));
        assert_eq!(c.now_meeting_at(t0 + 120 * S), 100 * S);
        assert_eq!(
            c.pauses(),
            &[Pause {
                at_meeting_sec: 60.0,
                duration_sec: 20.0
            }]
        );
    }

    #[test]
    fn two_pauses_accumulate() {
        let t0 = Instant::now();
        let mut c = MeetingClock::start_at(t0);
        c.pause_at(t0 + 10 * S);
        c.resume_at(t0 + 15 * S);
        c.pause_at(t0 + 20 * S);
        c.resume_at(t0 + 30 * S);
        assert_eq!(c.now_meeting_at(t0 + 40 * S), 25 * S);
        assert_eq!(c.pauses()[1].at_meeting_sec, 15.0);
    }
}
