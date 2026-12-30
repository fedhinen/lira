//! Quita del micro el eco del altavoz con DTLN-aec (dos redes LSTM pequeñas), con la pista
//! del sistema como referencia. Sigue a `crates/aec` de Anarlog (MIT, © Fastrepl), con los
//! modelos de https://github.com/breizhn/DTLN-aec (MIT, © Nils L. Westhausen).
use crate::models::{ModelId, ensure_model};
use crate::{Error, Result, SAMPLE_RATE, ort_env};
use parakeet_rs::ort::{self, session::{Session, builder::AutoDevicePolicy}, value::TensorRef};
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

const BLOCK: usize = 512;
const SHIFT: usize = 128;
const BINS: usize = BLOCK / 2 + 1;
const STATE: [usize; 4] = [1, 2, 128, 2];
const STATE_LEN: usize = 2 * 128 * 2;
/// Lo que el micro espera a la pista del sistema antes de darla por callada (1 s).
const MAX_WAIT: usize = SAMPLE_RATE as usize;

/// Empareja las dos pistas en bloques de `SHIFT` muestras del mismo instante.
#[derive(Default)]
struct Pairs {
    mic: Vec<f32>,
    // shortcut: crece (~64 KB/s) si el micro deja de llegar; limitarlo si eso llega a pasar.
    system: Vec<f32>,
    /// Muestras del sistema dadas por silencio que aún pueden llegar: se descartan.
    late: usize,
}

impl Pairs {
    /// Añade audio y devuelve los tramos ya emparejados, de igual longitud.
    fn push(&mut self, mic: &[f32], system: &[f32]) -> (Vec<f32>, Vec<f32>) {
        self.mic.extend_from_slice(mic);
        let skip = self.late.min(system.len());
        self.late -= skip;
        self.system.extend_from_slice(&system[skip..]);
        let min = self.mic.len().saturating_sub(MAX_WAIT);
        if self.system.len() < min {
            self.late += min - self.system.len();
            self.system.resize(min, 0.0);
        }
        let n = self.mic.len().min(self.system.len()) / SHIFT * SHIFT;
        (self.mic.drain(..n).collect(), self.system.drain(..n).collect())
    }
}

pub struct EchoCanceller {
    pairs: Pairs,
    /// Red que enmascara el espectro y red que retoca la señal, con su estado.
    nets: [(Session, Vec<f32>); 2],
    fft: Arc<dyn RealToComplex<f32>>,
    ifft: Arc<dyn ComplexToReal<f32>>,
    mic: Vec<f32>,
    system: Vec<f32>,
    out: Vec<f32>,
    /// La salida va `BLOCK - SHIFT` muestras por detrás: se quitan al principio.
    skip: usize,
}

impl EchoCanceller {
    pub fn load(mut progress: impl FnMut(&str, u64, Option<u64>)) -> Result<Self> {
        let dir = ensure_model(ModelId::DtlnAec, &mut progress)?;
        let env = ort_env()?;
        let net = |name| -> Result<(Session, Vec<f32>)> {
            let session = Session::builder(&env)?
                .with_intra_threads(1)
                .map_err(ort::Error::from)?
                // Por defecto `ort` elige CoreML, que parte estas redes en trozos y es más lento.
                .with_auto_device(AutoDevicePolicy::PreferCPU)
                .map_err(ort::Error::from)?
                .commit_from_file(dir.join(name))?;
            Ok((session, vec![0.0; STATE_LEN]))
        };
        let mut planner = RealFftPlanner::new();
        Ok(Self {
            pairs: Pairs::default(),
            nets: [net("model_128_1.onnx")?, net("model_128_2.onnx")?],
            fft: planner.plan_fft_forward(BLOCK),
            ifft: planner.plan_fft_inverse(BLOCK),
            mic: vec![0.0; BLOCK],
            system: vec![0.0; BLOCK],
            out: vec![0.0; BLOCK],
            skip: BLOCK - SHIFT,
        })
    }

    /// Audio nuevo de las dos pistas a 16 kHz. Devuelve el micro sin eco, alineado con el
    /// original: la muestra i de la salida es la muestra i del micro.
    pub fn push(&mut self, mic: &[f32], system: &[f32]) -> Result<Vec<f32>> {
        let (mic, system) = self.pairs.push(mic, system);
        let mut out = Vec::with_capacity(mic.len());
        for (m, s) in mic.as_chunks::<SHIFT>().0.iter().zip(system.as_chunks::<SHIFT>().0) {
            shift_in(&mut self.mic, m);
            shift_in(&mut self.system, s);
            self.block()?;
            out.extend_from_slice(&self.out[..SHIFT]);
        }
        let n = self.skip.min(out.len());
        self.skip -= n;
        out.drain(..n);
        Ok(out)
    }

    fn block(&mut self) -> Result<()> {
        let err = |e: realfft::FftError| Error::Audio(format!("fft: {e}"));
        let mut spec = self.fft.make_output_vec();
        let mut far = self.fft.make_output_vec();
        self.fft.process(&mut self.mic.clone(), &mut spec).map_err(err)?;
        self.fft.process(&mut self.system.clone(), &mut far).map_err(err)?;
        let mag = |v: &[realfft::num_complex::Complex<f32>]| v.iter().map(|c| c.norm()).collect::<Vec<_>>();
        let mask = run(&mut self.nets[0], &mag(&spec), &mag(&far), BINS)?;
        for (c, m) in spec.iter_mut().zip(mask) {
            *c *= m / BLOCK as f32;
        }
        let mut estimate = vec![0.0; BLOCK];
        self.ifft.process(&mut spec, &mut estimate).map_err(err)?;
        let clean = run(&mut self.nets[1], &estimate, &self.system, BLOCK)?;
        shift_in(&mut self.out, &[0.0; SHIFT]);
        self.out.iter_mut().zip(clean).for_each(|(o, x)| *o += x);
        Ok(())
    }
}

fn shift_in(buf: &mut [f32], new: &[f32]) {
    buf.copy_within(new.len().., 0);
    let at = buf.len() - new.len();
    buf[at..].copy_from_slice(new);
}

/// Un paso de una red: actualiza su estado y devuelve la salida.
fn run((session, state): &mut (Session, Vec<f32>), mic: &[f32], system: &[f32], n: usize) -> Result<Vec<f32>> {
    let out = session.run(ort::inputs![
        TensorRef::from_array_view(([1usize, 1, n], mic))?,
        TensorRef::from_array_view((STATE, state.as_slice()))?,
        TensorRef::from_array_view(([1usize, 1, n], system))?,
    ])?;
    let clean = out["Identity"].try_extract_tensor::<f32>()?.1.to_vec();
    state.copy_from_slice(out["Identity_1"].try_extract_tensor::<f32>()?.1);
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::tinyasr::tests::say;

    #[test]
    fn pairs_wait_for_the_system_and_stay_aligned() {
        let wave = |from: usize, n: usize| (from..from + n).map(|i| i as f32).collect::<Vec<_>>();
        let mut p = Pairs::default();
        assert!(p.push(&wave(0, 1000), &[]).0.is_empty(), "espera al sistema");
        let (m, s) = p.push(&[], &wave(0, 1000));
        assert_eq!((m.len(), &m), (1000 / SHIFT * SHIFT, &s));
        // El sistema se detiene: el micro sale con 1 s de espera como máximo.
        let (m, s) = p.push(&wave(1000, 3 * MAX_WAIT), &[]);
        assert!(p.mic.len() <= MAX_WAIT + SHIFT && m.len() > MAX_WAIT);
        assert_eq!(s[1000 - 896..], vec![0.0; s.len() - 104]);
        // Al volver, lo atrasado se descarta y las pistas siguen a la par.
        let (m, s) = p.push(&[], &wave(1000, 3 * MAX_WAIT));
        let at = m.iter().zip(&s).position(|(_, s)| *s != 0.0).unwrap();
        assert!(at < SHIFT);
        assert_eq!(m[at..], s[at..]);
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// Modelo real: quita el eco, conserva la voz propia y no depende de los trozos.
    #[test]
    #[ignore]
    fn real_model_cancels_echo_and_keeps_the_voice() {
        let far = say("Mónica", "Buenos días a todos. Hoy revisamos el presupuesto del proyecto.");
        let mut own = say("Samantha", "Good morning everyone. Today we review the project budget.");
        own.resize(far.len(), 0.0);
        own.iter_mut().for_each(|x| *x *= 0.2);
        // 20 ms tarde y a un 15 %, como en grabaciones reales.
        let echo: Vec<f32> =
            (std::iter::repeat_n(0.0, 320).chain(far.iter().map(|x| x * 0.15))).take(far.len()).collect();
        let clean = |mic: &[f32], chunk: usize| {
            let mut e = EchoCanceller::load(|_, _, _| {}).unwrap();
            let mut out = Vec::new();
            for (m, s) in mic.chunks(chunk).zip(far.chunks(chunk)) {
                out.extend(e.push(m, s).unwrap());
            }
            out
        };
        let out = clean(&echo, 3200);
        assert_eq!(out, clean(&echo, 1001));
        assert!(rms(&out) < rms(&echo) / 10.0, "{} de {}", rms(&out), rms(&echo));
        let out = clean(&own, 3200);
        let diff: Vec<f32> = out.iter().zip(&own).map(|(a, b)| a - b).collect();
        assert!(rms(&diff) < rms(&own) / 2.0, "{} de {}", rms(&diff), rms(&own));
    }
}
