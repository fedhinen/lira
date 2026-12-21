pub mod writer;

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("error de E/S: {0}")]
    Io(#[from] std::io::Error),
}
