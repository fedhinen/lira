use serde::{Deserialize, Serialize};

/// Etapa reintentable tras un error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Processing,
    Summarizing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeetingState {
    Idle,
    Recording,
    Paused,
    Processing,
    Summarizing,
    /// Rehaciendo la transcripción de una reunión ya procesada; al terminar no se resume.
    Retranscribing,
    Ready,
    Error { stage: Stage, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Start,
    Pause,
    Resume,
    Stop,
    ProcessingDone,
    /// Transcripción lista sin resumen: se pide después con `Regenerate`.
    Transcribed,
    SummaryDone,
    Fail(String),
    Retry,
    /// Rehacer el resumen con los segmentos guardados (desde Ready o tras fallar el resumen).
    Regenerate,
    /// Rehacer solo la transcripción, desde el audio.
    Retranscribe,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("transición inválida: {event:?} en {state:?}")]
pub struct TransitionError {
    pub state: MeetingState,
    pub event: Event,
}

impl MeetingState {
    pub fn transition(&self, event: Event) -> Result<Self, TransitionError> {
        use Event as E;
        use MeetingState as S;
        Ok(match (self, &event) {
            (S::Idle, E::Start) => S::Recording,
            (S::Recording, E::Pause) => S::Paused,
            (S::Paused, E::Resume) => S::Recording,
            (S::Recording | S::Paused, E::Stop) => S::Processing,
            (S::Processing, E::ProcessingDone) => S::Summarizing,
            (S::Processing | S::Retranscribing, E::Transcribed) => S::Ready,
            (S::Summarizing, E::SummaryDone) => S::Ready,
            (S::Ready | S::Error { .. }, E::Retranscribe) => S::Retranscribing,
            (S::Retranscribing, E::ProcessingDone) => S::Ready,
            (S::Processing | S::Retranscribing, E::Fail(m)) => S::Error {
                stage: Stage::Processing,
                message: m.clone(),
            },
            (S::Summarizing, E::Fail(m)) => S::Error {
                stage: Stage::Summarizing,
                message: m.clone(),
            },
            (
                S::Error {
                    stage: Stage::Processing,
                    ..
                },
                E::Retry,
            ) => S::Processing,
            (
                S::Error {
                    stage: Stage::Summarizing,
                    ..
                },
                E::Retry,
            ) => S::Summarizing,
            (
                S::Ready
                | S::Error {
                    stage: Stage::Summarizing,
                    ..
                },
                E::Regenerate,
            ) => S::Summarizing,
            _ => {
                return Err(TransitionError {
                    state: self.clone(),
                    event,
                });
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Event as E;
    use MeetingState as S;

    fn err(stage: Stage) -> S {
        S::Error {
            stage,
            message: "x".into(),
        }
    }

    fn all_states() -> Vec<S> {
        vec![
            S::Idle,
            S::Recording,
            S::Paused,
            S::Processing,
            S::Summarizing,
            S::Retranscribing,
            S::Ready,
            err(Stage::Processing),
            err(Stage::Summarizing),
        ]
    }

    fn all_events() -> Vec<E> {
        vec![
            E::Start,
            E::Pause,
            E::Resume,
            E::Stop,
            E::ProcessingDone,
            E::Transcribed,
            E::SummaryDone,
            E::Fail("x".into()),
            E::Retry,
            E::Regenerate,
            E::Retranscribe,
        ]
    }

    fn valid() -> Vec<(S, E, S)> {
        vec![
            (S::Idle, E::Start, S::Recording),
            (S::Recording, E::Pause, S::Paused),
            (S::Paused, E::Resume, S::Recording),
            (S::Recording, E::Stop, S::Processing),
            (S::Paused, E::Stop, S::Processing),
            (S::Processing, E::ProcessingDone, S::Summarizing),
            (S::Processing, E::Transcribed, S::Ready),
            (S::Retranscribing, E::Transcribed, S::Ready),
            (S::Summarizing, E::SummaryDone, S::Ready),
            (S::Processing, E::Fail("x".into()), err(Stage::Processing)),
            (S::Summarizing, E::Fail("x".into()), err(Stage::Summarizing)),
            (err(Stage::Processing), E::Retry, S::Processing),
            (err(Stage::Summarizing), E::Retry, S::Summarizing),
            (S::Ready, E::Regenerate, S::Summarizing),
            (err(Stage::Summarizing), E::Regenerate, S::Summarizing),
            (S::Ready, E::Retranscribe, S::Retranscribing),
            (err(Stage::Processing), E::Retranscribe, S::Retranscribing),
            (err(Stage::Summarizing), E::Retranscribe, S::Retranscribing),
            (S::Retranscribing, E::ProcessingDone, S::Ready),
            (S::Retranscribing, E::Fail("x".into()), err(Stage::Processing)),
        ]
    }

    #[test]
    fn valid_transitions() {
        for (from, ev, to) in valid() {
            assert_eq!(from.transition(ev.clone()), Ok(to), "{from:?} + {ev:?}");
        }
    }

    #[test]
    fn every_other_pair_is_rejected() {
        let valid = valid();
        for s in all_states() {
            for e in all_events() {
                if valid.iter().any(|(f, ev, _)| *f == s && *ev == e) {
                    continue;
                }
                assert!(
                    s.transition(e.clone()).is_err(),
                    "{s:?} + {e:?} debía fallar"
                );
            }
        }
    }
}
