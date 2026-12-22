//! Hilo escritor: recibe bloques mono por canal y los escribe a dos WAV
//! alineados, de modo que `muestra_i ↔ t = i / SAMPLE_RATE` en ambas pistas.
use crossbeam_channel::Receiver;
use std::io;
use std::path::Path;

pub const SAMPLE_RATE: u32 = 48_000;
/// Huecos de PTS mayores que esto se rellenan con silencio.
const GAP_FILL_SEC: f64 = 0.050;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Track {
    Mic = 0,
    System = 1,
}

#[derive(Debug)]
pub struct Block {
    pub track: Track,
    /// PTS en segundos (reloj de host, común a ambas pistas).
    pub pts: f64,
    /// Muestras mono f32.
    pub samples: Vec<f32>,
}

#[derive(Debug)]
pub enum Msg {
    Block(Block),
    Pause,
    Resume,
    Stop,
}

/// Mezcla a mono. Cada entrada es `(canales, muestras)` de un `AudioBuffer`:
/// vale tanto para un buffer entrelazado como para uno por canal.
/// Sistema: media de todos los canales. Micrófono: solo el canal 0.
pub fn to_mono(buffers: &[(usize, &[f32])], track: Track) -> Vec<f32> {
    let channels: Vec<(&[f32], usize, usize)> = buffers
        .iter()
        .filter(|(n, _)| *n > 0)
        .flat_map(|&(n, s)| (0..n).map(move |c| (s, n, c)))
        .collect();
    let Some(frames) = channels.iter().map(|(s, n, _)| s.len() / n).min() else {
        return Vec::new();
    };
    let used = match track {
        Track::Mic => &channels[..1],
        Track::System => &channels[..],
    };
    let k = used.len() as f32;
    (0..frames)
        .map(|i| used.iter().map(|(s, n, c)| s[i * n + c]).sum::<f32>() / k)
        .collect()
}

/// Decide cuánto silencio insertar antes de cada bloque. Sin E/S.
#[derive(Debug, Default)]
pub struct Aligner {
    origin: Option<f64>,
    paused: bool,
    /// PTS del final del último bloque antes de la pausa, hasta el primer bloque tras reanudar.
    pause_pts: Option<f64>,
    paused_secs: f64,
    last_end_pts: f64,
    pub written: [u64; 2],
}

impl Aligner {
    /// Devuelve las muestras de silencio a insertar antes del bloque, o `None` si se descarta (pausa).
    // shortcut: el origen es el primer bloque que llega; si la otra pista trae un PTS anterior,
    // se queda adelantada ese tiempo (unos ms). Si en el plan 02 se mide desfase, usar el host clock al arrancar.
    pub fn block(&mut self, track: Track, pts: f64, n: usize) -> Option<u64> {
        if self.paused {
            return None;
        }
        if let Some(p) = self.pause_pts.take() {
            self.paused_secs += (pts - p).max(0.0);
        }
        let origin = *self.origin.get_or_insert(pts);
        let sr = f64::from(SAMPLE_RATE);
        let expected = ((pts - origin - self.paused_secs) * sr).round() as i64;
        let gap = expected - self.written[track as usize] as i64;
        let pad = if gap as f64 > GAP_FILL_SEC * sr {
            gap as u64
        } else {
            0
        };
        self.written[track as usize] += pad + n as u64;
        self.last_end_pts = self.last_end_pts.max(pts + n as f64 / sr);
        Some(pad)
    }

    pub fn pause(&mut self) {
        if !self.paused && self.origin.is_some() {
            self.pause_pts = Some(self.last_end_pts);
        }
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Silencio a añadir al final de cada pista para que ambas midan lo mismo.
    pub fn finish(&mut self) -> [u64; 2] {
        let max = self.written[0].max(self.written[1]);
        let pads = self.written.map(|w| max - w);
        self.written = [max; 2];
        pads
    }
}

#[derive(Debug, Clone, Copy)]
pub struct WriterStats {
    pub samples: u64,
}

/// Bucle del hilo escritor. Termina con `Msg::Stop` o al cerrarse el canal.
pub fn run(rx: Receiver<Msg>, dir: &Path) -> Result<WriterStats, hound::Error> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut wavs = [
        hound::WavWriter::create(dir.join(lira_core::paths::MIC_WAV), spec)?,
        hound::WavWriter::create(dir.join(lira_core::paths::SYSTEM_WAV), spec)?,
    ];
    let mut al = Aligner::default();
    let silence = |w: &mut hound::WavWriter<_>, n: u64| -> Result<(), hound::Error> {
        (0..n).try_for_each(|_| w.write_sample(0.0f32))
    };
    for msg in rx {
        match msg {
            Msg::Block(b) => {
                if let Some(pad) = al.block(b.track, b.pts, b.samples.len()) {
                    let w = &mut wavs[b.track as usize];
                    silence(w, pad)?;
                    b.samples.iter().try_for_each(|&s| w.write_sample(s))?;
                }
            }
            Msg::Pause => al.pause(),
            Msg::Resume => al.resume(),
            Msg::Stop => break,
        }
    }
    let pads = al.finish();
    for (w, pad) in wavs.iter_mut().zip(pads) {
        silence(w, pad)?;
    }
    let [mic, sys] = wavs;
    mic.finalize()?;
    sys.finalize()?;
    Ok(WriterStats {
        samples: al.written[0],
    })
}

/// Repara un WAV que no se cerró (cierre forzado): reescribe los tamaños de RIFF y de
/// `data` a partir de la longitud real del archivo, recortada a muestras completas.
/// Devuelve la duración resultante en segundos.
pub fn repair_wav(path: &Path) -> io::Result<f64> {
    use std::fs::OpenOptions;
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut f = OpenOptions::new().read(true).write(true).open(path)?;
    let len = f.metadata()?.len();
    let mut pos = 12u64;
    loop {
        let mut hdr = [0u8; 8];
        f.seek(SeekFrom::Start(pos))?;
        f.read_exact(&mut hdr)?;
        if &hdr[..4] == b"data" {
            let data = (len - pos - 8) / 4 * 4; // muestras f32 mono completas
            f.set_len(pos + 8 + data)?;
            f.seek(SeekFrom::Start(4))?;
            f.write_all(&((pos + data) as u32).to_le_bytes())?;
            f.seek(SeekFrom::Start(pos + 4))?;
            f.write_all(&(data as u32).to_le_bytes())?;
            return Ok(data as f64 / 4.0 / f64::from(SAMPLE_RATE));
        }
        pos += 8 + u64::from(u32::from_le_bytes(hdr[4..].try_into().unwrap()));
        if pos + 8 > len {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "WAV sin chunk data"));
        }
    }
}

impl From<hound::Error> for crate::CaptureError {
    fn from(e: hound::Error) -> Self {
        match e {
            hound::Error::IoError(e) => Self::Io(e),
            e => Self::Io(io::Error::other(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;

    const SR: f64 = SAMPLE_RATE as f64;

    #[test]
    fn mono_planar_and_interleaved() {
        let l = [1.0, 1.0];
        let r = [0.0, 0.5];
        assert_eq!(to_mono(&[(1, &l), (1, &r)], Track::System), vec![0.5, 0.75]);
        assert_eq!(to_mono(&[(1, &l), (1, &r)], Track::Mic), vec![1.0, 1.0]);
        let inter = [1.0, 0.0, 1.0, 0.5];
        assert_eq!(to_mono(&[(2, &inter)], Track::System), vec![0.5, 0.75]);
        assert_eq!(to_mono(&[(2, &inter)], Track::Mic), vec![1.0, 1.0]);
        assert!(to_mono(&[], Track::Mic).is_empty());
    }

    #[test]
    fn late_track_is_padded() {
        let mut a = Aligner::default();
        assert_eq!(a.block(Track::Mic, 10.0, 480), Some(0));
        assert_eq!(a.block(Track::System, 10.2, 480), Some(9600));
    }

    #[test]
    fn small_jitter_not_padded_big_gap_padded() {
        let mut a = Aligner::default();
        a.block(Track::Mic, 0.0, 480); // 10 ms
        assert_eq!(a.block(Track::Mic, 0.03, 480), Some(0)); // hueco de 20 ms
        let pad = a.block(Track::Mic, 1.0, 480).unwrap();
        assert_eq!(pad, (1.0 * SR) as u64 - 960);
    }

    #[test]
    fn pause_is_not_filled() {
        let mut a = Aligner::default();
        a.block(Track::Mic, 0.0, 48_000);
        a.block(Track::System, 0.0, 48_000);
        a.pause();
        assert_eq!(a.block(Track::Mic, 1.0, 480), None);
        a.resume();
        // 20 s después: sin relleno en ninguna pista.
        assert_eq!(a.block(Track::Mic, 21.0, 48_000), Some(0));
        assert_eq!(a.block(Track::System, 21.0, 48_000), Some(0));
        // Y el relleno de huecos sigue funcionando tras la pausa.
        assert_eq!(a.block(Track::System, 23.0, 480), Some(48_000));
    }

    #[test]
    fn finish_equalizes() {
        let mut a = Aligner::default();
        a.block(Track::Mic, 0.0, 100);
        a.block(Track::System, 0.0, 60);
        assert_eq!(a.finish(), [0, 40]);
    }

    #[test]
    fn writes_two_aligned_wavs() {
        let dir = std::env::temp_dir().join(format!("lira-writer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = unbounded();
        tx.send(Msg::Block(Block {
            track: Track::Mic,
            pts: 5.0,
            samples: vec![0.1; 4800],
        }))
        .unwrap();
        tx.send(Msg::Block(Block {
            track: Track::System,
            pts: 5.5,
            samples: vec![0.2; 4800],
        }))
        .unwrap();
        tx.send(Msg::Stop).unwrap();
        run(rx, &dir).unwrap();
        for f in [lira_core::paths::MIC_WAV, lira_core::paths::SYSTEM_WAV] {
            let r = hound::WavReader::open(dir.join(f)).unwrap();
            assert_eq!(r.spec().sample_rate, SAMPLE_RATE);
            assert_eq!(r.len(), 24_000 + 4800, "{f}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn repair_unfinalized_wav() {
        let dir = std::env::temp_dir().join(format!("lira-repair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(&p, spec).unwrap();
        (0..1000).for_each(|_| w.write_sample(0.25f32).unwrap());
        w.flush().unwrap();
        // Simula un cierre forzado: la cabecera queda sin actualizar y sobra un byte suelto.
        std::mem::forget(w);
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        std::io::Write::write_all(&mut f, &[1]).unwrap();
        drop(f);
        assert_eq!(repair_wav(&p).unwrap(), 1000.0 / f64::from(SAMPLE_RATE));
        let r = hound::WavReader::open(&p).unwrap();
        assert_eq!(r.len(), 1000);
        std::fs::remove_dir_all(&dir).ok();
    }
}
