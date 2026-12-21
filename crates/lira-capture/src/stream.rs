//! Configuración de `SCStream` y manejadores de salida (callbacks de SCK).
use crate::writer::{Block, Msg, SAMPLE_RATE, Track, to_mono};
use crossbeam_channel::Sender;
use screencapturekit::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub fn open(tx: &Sender<Msg>, dropped: &Arc<AtomicU64>) -> Result<SCStream, crate::CaptureError> {
    let content = SCShareableContent::get()?;
    let display = content
        .displays()
        .into_iter()
        .next()
        .ok_or(crate::CaptureError::NoDisplay)?;
    let filter = SCContentFilter::create()
        .with_display(&display)
        .with_excluding_windows(&[])
        .build()?;
    // SCK exige un filtro de display; el video se reduce al mínimo y se descarta.
    let config = SCStreamConfiguration::new()
        .with_width(2)
        .with_height(2)
        .with_minimum_frame_interval(&CMTime::new(1, 1))
        .with_captures_audio(true)
        .with_sample_rate(SAMPLE_RATE as i32)
        .with_channel_count(2)
        .with_excludes_current_process_audio(true)
        .with_captures_microphone(true)?;

    let mut stream = SCStream::new(&filter, &config)?;
    // Sin manejador de Screen, SCK registra "stream output NOT found" por cada frame.
    stream.add_output_handler(
        |_: CMSampleBuffer, _: SCStreamOutputType| {},
        SCStreamOutputType::Screen,
    )?;
    for (kind, track) in [
        (SCStreamOutputType::Audio, Track::System),
        (SCStreamOutputType::Microphone, Track::Mic),
    ] {
        let tx = tx.clone();
        let dropped = dropped.clone();
        stream.add_output_handler(
            move |sample: CMSampleBuffer, _: SCStreamOutputType| {
                // Bloque ilegible o no f32: se cuenta como perdido.
                let sent =
                    block_from(&sample, track).is_some_and(|b| tx.try_send(Msg::Block(b)).is_ok());
                if !sent {
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
            },
            kind,
        )?;
    }
    Ok(stream)
}

/// Copia las muestras f32 del `AudioBufferList` (sin suponer entrelazado) y las baja a mono.
fn block_from(sample: &CMSampleBuffer, track: Track) -> Option<Block> {
    if !sample.format_description()?.audio_is_float() {
        return None;
    }
    let pts = sample.presentation_timestamp().as_seconds()?;
    let list = sample.audio_buffer_list().ok()?;
    let owned: Vec<(usize, Vec<f32>)> = (&list)
        .into_iter()
        .map(|b| {
            let s = b
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_ne_bytes(*c))
                .collect();
            (b.number_channels as usize, s)
        })
        .collect();
    let refs: Vec<(usize, &[f32])> = owned.iter().map(|(n, s)| (*n, s.as_slice())).collect();
    Some(Block {
        track,
        pts,
        samples: to_mono(&refs, track),
    })
}
