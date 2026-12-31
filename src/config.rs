use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Config {
    /// A managed model name such as "base.en".
    pub model: String,
    /// Use a local GGML file instead of downloading a named model.
    pub model_path: Option<PathBuf>,
    /// Override the managed whisper-server executable.
    pub server_path: Option<PathBuf>,
    /// Defaults to ~/local-models.
    pub root: Option<PathBuf>,
    /// Whisper language code, or "auto" for multilingual models.
    pub language: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            model: "base.en".into(),
            model_path: None,
            server_path: None,
            root: None,
            language: "en".into(),
        }
    }
}
