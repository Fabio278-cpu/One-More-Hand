//! Specifiche modelli GGUF e raccomandazione della quantizzazione.
//!
//! Viene letto solo l'intestazione (primi 24 byte) del file GGUF per capire
//! versione, numero di tensori e allineamento, senza caricare il modello.

use crate::error::Error;
use crate::Result;
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Magic number di un file GGUF v3.
pub const GGUF_MAGIC: &[u8; 4] = b"GGUF";

/// Dimensione dell'intestazione GGUF fissata da questo parser (byte).
pub const GGUF_HEADER_LEN: usize = 24;

/// Intestazione di un file GGUF.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GgufHeader {
    pub version: u32,
    pub tensor_count: u32,
    pub metadata_kv_count: u32,
    pub alignment: u64,
}

/// Legge l'intestazione GGUF di un file.
pub fn read_gguf_header(path: &Path) -> Result<GgufHeader> {
    let mut file = File::open(path).map_err(|e| Error::Model(format!("apertura modello: {e}")))?;
    let mut header = [0u8; GGUF_HEADER_LEN];
    file.read_exact(&mut header)
        .map_err(|e| Error::Model(format!("lettura intestazione GGUF: {e}")))?;
    if &header[0..4] != GGUF_MAGIC {
        return Err(Error::Model(
            "magic GGUF mancante: il file non è un modello GGUF".into(),
        ));
    }
    Ok(GgufHeader {
        version: u32::from_le_bytes(header[4..8].try_into().unwrap()),
        tensor_count: u32::from_le_bytes(header[8..12].try_into().unwrap()),
        metadata_kv_count: u32::from_le_bytes(header[12..16].try_into().unwrap()),
        alignment: u64::from_le_bytes(header[16..24].try_into().unwrap()),
    })
}

/// Specifiche di un modello quantizzato disponibile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSpec {
    pub path: String,
    pub name: String,
    pub size_mb: i64,
    pub quantization: String, // es. "Q4_K_M", "Q5_K_M", "Q8_0", "F16"
    /// RAM minima richiesta per caricare il modello (inclusa stima del contesto).
    pub ram_min_mb: i64,
    pub context_len: i32,
}

/// Motore di esecuzione consigliato.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    /// llama.cpp in esecuzione locale sul PC.
    PcLlamaCli,
    /// llama.cpp in esecuzione sul telefono, raggiunto via RPC cifrato.
    PhoneLlamaJni,
}

impl std::fmt::Display for EngineKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineKind::PcLlamaCli => write!(f, "PC locale (llama.cpp)"),
            EngineKind::PhoneLlamaJni => write!(f, "Telefono (llama.cpp via RPC)"),
        }
    }
}

/// Raccomanda il modello più grande che entra nella RAM del telefono con margine
/// e sceglie il motore più veloce in base alla velocità del collegamento.
pub struct ModelRecommender {
    pub phone_ram_mb: i64,
    pub pc_ram_mb: i64,
    pub conn_mbps: f64,
    /// Frazione della RAM del telefono lasciata disponibile al modello (0..1).
    pub margin_fraction: f64,
}

impl Default for ModelRecommender {
    fn default() -> Self {
        Self {
            phone_ram_mb: 0,
            pc_ram_mb: 0,
            conn_mbps: 0.0,
            margin_fraction: 0.75,
        }
    }
}

impl ModelRecommender {
    pub fn recommend(&self, specs: &[ModelSpec]) -> Option<Recommendation> {
        let phone_budget = (self.phone_ram_mb as f64 * self.margin_fraction) as i64;

        let mut best: Option<&ModelSpec> = None;
        for spec in specs {
            // Il modello deve entrare nella RAM del telefono con margine.
            if spec.ram_min_mb > phone_budget {
                continue;
            }
            best = match best {
                None => Some(spec),
                Some(b) if spec.size_mb > b.size_mb => Some(spec),
                Some(b) => Some(b),
            };
        }

        let spec = best?;
        let engine = if self.conn_mbps < 2.0 {
            // Collegamento troppo lento per lo streaming RPC: esegue sul PC.
            EngineKind::PcLlamaCli
        } else {
            EngineKind::PhoneLlamaJni
        };
        let reason = format!(
            "consigliato {} (quantizzazione {}, {} MB) per {} MB di budget RAM sul telefono; collegamento {:.1} MB/s -> motore {}",
            spec.name,
            spec.quantization,
            spec.size_mb,
            phone_budget,
            self.conn_mbps,
            engine
        );
        Some(Recommendation {
            spec: spec.clone(),
            engine,
            reason,
        })
    }
}

pub struct Recommendation {
    pub spec: ModelSpec,
    pub engine: EngineKind,
    pub reason: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_gguf_fixture(
        dir: &std::path::Path,
        version: u32,
        alignment: u64,
    ) -> std::path::PathBuf {
        let path = dir.join(format!("fixture-{version}.gguf"));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"GGUF").unwrap();
        file.write_all(&version.to_le_bytes()).unwrap();
        file.write_all(&0u32.to_le_bytes()).unwrap(); // tensor_count
        file.write_all(&0u32.to_le_bytes()).unwrap(); // kv_count
        file.write_all(&alignment.to_le_bytes()).unwrap();
        path
    }

    #[test]
    fn read_gguf_header_ok() {
        let dir = std::env::temp_dir();
        let path = write_gguf_fixture(&dir, 3, 32);
        let header = read_gguf_header(&path).unwrap();
        assert_eq!(header.version, 3);
        assert_eq!(header.tensor_count, 0);
        assert_eq!(header.metadata_kv_count, 0);
        assert_eq!(header.alignment, 32);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn read_gguf_header_bad_magic() {
        let dir = std::env::temp_dir();
        let path = dir.join("not-a-model.gguf");
        let mut buf = b"NOPE".to_vec();
        buf.extend_from_slice(&[0u8; 20]);
        std::fs::write(&path, buf).unwrap();
        let res = read_gguf_header(&path);
        assert!(res.is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn recommender_picks_largest_fitting_model() {
        let rec = ModelRecommender {
            phone_ram_mb: 6144,
            pc_ram_mb: 16384,
            conn_mbps: 10.0,
            ..Default::default()
        };
        let specs = vec![
            ModelSpec {
                path: "/m/small.gguf".into(),
                name: "small".into(),
                size_mb: 1024,
                quantization: "Q4_K_M".into(),
                ram_min_mb: 1500,
                context_len: 4096,
            },
            ModelSpec {
                path: "/m/large.gguf".into(),
                name: "large".into(),
                size_mb: 4096,
                quantization: "Q8_0".into(),
                ram_min_mb: 5000, // entra nel budget 4608 MB? no: 5000 > 4608 -> scartato
                context_len: 4096,
            },
            ModelSpec {
                path: "/m/medium.gguf".into(),
                name: "medium".into(),
                size_mb: 2500,
                quantization: "Q5_K_M".into(),
                ram_min_mb: 3000,
                context_len: 4096,
            },
        ];
        let r = rec.recommend(&specs).unwrap();
        assert_eq!(r.spec.name, "medium"); // large scartato per RAM
        assert!(matches!(r.engine, EngineKind::PhoneLlamaJni));
    }

    #[test]
    fn recommender_uses_pc_when_connection_slow() {
        let rec = ModelRecommender {
            phone_ram_mb: 6144,
            pc_ram_mb: 16384,
            conn_mbps: 1.0,
            ..Default::default()
        };
        let specs = vec![ModelSpec {
            path: "/m/m.gguf".into(),
            name: "m".into(),
            size_mb: 2000,
            quantization: "Q4_K_M".into(),
            ram_min_mb: 3000,
            context_len: 4096,
        }];
        let r = rec.recommend(&specs).unwrap();
        assert!(matches!(r.engine, EngineKind::PcLlamaCli));
    }

    #[test]
    fn recommender_none_when_nothing_fits() {
        let rec = ModelRecommender {
            phone_ram_mb: 2048,
            pc_ram_mb: 16384,
            conn_mbps: 10.0,
            ..Default::default()
        };
        let specs = vec![ModelSpec {
            path: "/m/m.gguf".into(),
            name: "m".into(),
            size_mb: 8000,
            quantization: "Q8_0".into(),
            ram_min_mb: 9000,
            context_len: 4096,
        }];
        assert!(rec.recommend(&specs).is_none());
    }
}
