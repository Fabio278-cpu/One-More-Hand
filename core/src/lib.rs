//! # omh-core
//!
//! Nucleo condiviso di One More Hand (PC + telefono Android).
//!
//! Moduli:
//! - `protocol`   – frame di rete e messaggi protobuf (wire-compatibili con `docs/proto/omh.proto`)
//! - `transport`  – lettura/scrittura frame su socket TCP (lato PC)
//! - `crypto`     – handshake X25519, SAS di pairing, canale cifrato AES-GCM
//! - `pairing`    – macchina a stati del pairing (riferimento; specchio su Android in Kotlin)
//! - `metrics`    – misure RAM/CPU/batteria/temperatura/velocità collegamento
//! - `model`      – specifiche modelli GGUF e raccomandazione quantizzazione
//! - `scheduler`  – scelta della modalità di esecuzione (PC / telefono / condiviso / separati)
//!
//! Crate puro Rust: si compila su host Windows/Linux e, in prospettiva, su Android (NDK).
//! Nessuna dipendenza da chiavi o password hardcodate.

pub mod crypto;
pub mod error;
pub mod metrics;
pub mod model;
pub mod pairing;
pub mod protocol;
pub mod scheduler;
pub mod transport;

/// Tipo di risultato abbreviato usato in tutto il core.
pub type Result<T> = std::result::Result<T, error::Error>;

pub use error::Error;
