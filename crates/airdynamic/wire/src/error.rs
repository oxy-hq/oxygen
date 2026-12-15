/// A world file that does not parse or validate.
#[derive(Debug, thiserror::Error)]
pub enum WireError {
    #[error("world file: {path}: {reason}")]
    Definition { path: String, reason: String },
}
