//! Lectura de WAV que aún no se han cerrado: su cabecera no trae los tamaños.
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Posición de la primera muestra, justo tras la cabecera del chunk `data`.
pub fn data_start(f: &mut (impl Read + Seek)) -> io::Result<u64> {
    let len = f.seek(SeekFrom::End(0))?;
    let mut pos = 12u64;
    loop {
        let mut hdr = [0u8; 8];
        f.seek(SeekFrom::Start(pos))?;
        f.read_exact(&mut hdr)?;
        pos += 8;
        if &hdr[..4] == b"data" {
            return Ok(pos);
        }
        pos += u64::from(u32::from_le_bytes(hdr[4..].try_into().unwrap()));
        if pos + 8 > len {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "WAV sin chunk data"));
        }
    }
}

/// Repara un WAV que no se cerró (cierre forzado): reescribe los tamaños de RIFF y de
/// `data` a partir de la longitud real del archivo, recortada a muestras completas.
/// Devuelve la duración resultante en segundos.
pub fn repair_wav(path: &Path) -> io::Result<f64> {
    let mut f = OpenOptions::new().read(true).write(true).open(path)?;
    let start = data_start(&mut f)?;
    // `fmt ` es siempre el primer chunk: bytes por segundo (28) y por muestra (32).
    let mut fmt = [0u8; 6];
    f.seek(SeekFrom::Start(28))?;
    f.read_exact(&mut fmt)?;
    let per_sec = u32::from_le_bytes([fmt[0], fmt[1], fmt[2], fmt[3]]);
    let align = u64::from(u16::from_le_bytes([fmt[4], fmt[5]]));
    if per_sec == 0 || align == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "WAV con formato inválido"));
    }
    let data = (f.metadata()?.len() - start) / align * align;
    f.set_len(start + data)?;
    f.seek(SeekFrom::Start(4))?;
    f.write_all(&((start - 8 + data) as u32).to_le_bytes())?;
    f.seek(SeekFrom::Start(start - 4))?;
    f.write_all(&(data as u32).to_le_bytes())?;
    Ok(data as f64 / f64::from(per_sec))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_unfinalized_wav() {
        for (rate, bits, format) in [
            (48_000, 32, hound::SampleFormat::Float),
            (16_000, 16, hound::SampleFormat::Int),
        ] {
            let p = std::env::temp_dir().join(format!("lira-repair-{bits}-{}.wav", std::process::id()));
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: rate,
                bits_per_sample: bits,
                sample_format: format,
            };
            let mut w = hound::WavWriter::create(&p, spec).unwrap();
            let write = |w: &mut hound::WavWriter<_>| match format {
                hound::SampleFormat::Float => w.write_sample(0.25f32).unwrap(),
                hound::SampleFormat::Int => w.write_sample(8_000i16).unwrap(),
            };
            (0..500).for_each(|_| write(&mut w));
            w.finalize().unwrap();
            // Simula un cierre forzado: la cabecera no cuenta lo último y sobra un byte suelto.
            let mut f = OpenOptions::new().append(true).open(&p).unwrap();
            f.write_all(&vec![0; 500 * bits as usize / 8 + 1]).unwrap();
            drop(f);
            assert_eq!(repair_wav(&p).unwrap(), 1000.0 / f64::from(rate));
            assert_eq!(hound::WavReader::open(&p).unwrap().len(), 1000);
            std::fs::remove_file(&p).ok();
        }
    }
}
