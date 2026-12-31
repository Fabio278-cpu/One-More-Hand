//! Esecuzione locale di llama.cpp sul PC tramite `llama-cli`.
//!
//! `llama-cli` va compilato da llama.cpp e copiato (con i modelli GGUF) nella
//! cartella del PC; il percorso va indicato nelle impostazioni dell'app.

use omh_core::error::Error;
use omh_core::Result;
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncReadExt};

pub struct LlamaCliRunner {
    pub cli_path: PathBuf,
}

pub struct InferenceResult {
    pub text: String,
    pub tokens: i64,
    pub ms_per_token: f64,
}

impl LlamaCliRunner {
    pub fn new<P: Into<PathBuf>>(cli_path: P) -> Self {
        Self {
            cli_path: cli_path.into(),
        }
    }

    /// Esegue un'inferenza locale. Restituisce il testo generato e, se
    /// parseabile dall'output di `llama-cli`, token e ms/token.
    pub async fn infer(
        &self,
        model: &str,
        prompt: &str,
        n_predict: i32,
        temperature: f32,
    ) -> Result<InferenceResult> {
        if !self.cli_path.exists() {
            return Err(Error::Model(format!(
                "llama-cli non trovato in {:?}",
                self.cli_path
            )));
        }
        if model.is_empty() {
            return Err(Error::Model("percorso modello GGUF non specificato".into()));
        }

        let mut child = tokio::process::Command::new(&self.cli_path)
            .args([
                "-m",
                model,
                "-p",
                prompt,
                "-n",
                &n_predict.to_string(),
                "--temp",
                &temperature.to_string(),
                "--verbose-prompt",
                "no",
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| Error::Model(format!("avvio llama-cli: {e}")))?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Model("llama-cli senza stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::Model("llama-cli senza stderr".into()))?;

        let mut text = String::new();
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        while let Some(line) = lines
            .next_line()
            .await
            .map_err(|e| Error::Model(format!("lettura stdout: {e}")))?
        {
            text.push_str(&line);
            text.push('\n');
        }

        let mut perf = String::new();
        tokio::io::BufReader::new(stderr)
            .read_to_string(&mut perf)
            .await
            .map_err(|e| Error::Model(format!("lettura stderr: {e}")))?;

        let status = child
            .wait()
            .await
            .map_err(|e| Error::Model(format!("attesa llama-cli: {e}")))?;
        if !status.success() {
            return Err(Error::Model(format!(
                "llama-cli fallito (codice {status:?}): {perf}"
            )));
        }

        let tokens = parse_number_before(&perf, "tokens/s").unwrap_or(-1.0) as i64;
        let ms_per_token = parse_number_before(&perf, "ms per token").unwrap_or(0.0);

        Ok(InferenceResult {
            text: text.trim().to_string(),
            tokens,
            ms_per_token,
        })
    }
}

/// Estrae il numero che precede una parola chiave nell'output di `llama-cli`.
fn parse_number_before(perf: &str, key: &str) -> Option<f64> {
    let idx = perf.find(key)?;
    let before = perf[..idx].trim();
    let token = before.split_whitespace().last()?;
    token.parse::<f64>().ok()
}
