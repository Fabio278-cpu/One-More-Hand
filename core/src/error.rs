//! Errori del core.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),

    #[error("codifica/decodifica frame: {0}")]
    Codec(String),

    #[error("crittografia: {0}")]
    Crypto(String),

    #[error("pairing: {0}")]
    Pairing(String),

    #[error("protocollo: {0}")]
    Protocol(String),

    #[error("modello: {0}")]
    Model(String),

    #[error("scheduler: {0}")]
    Scheduler(String),

    #[error("connessione chiusa dal peer")]
    ConnectionClosed,

    #[error("telefono disconnesso")]
    PhoneDisconnected,
}
