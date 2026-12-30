//! Lectura de WAV que aún no se han cerrado: su cabecera no trae los tamaños.
use std::io::{self, Read, Seek, SeekFrom};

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
