//! Messaggi del protocollo One More Hand.
//!
//! Wire-compatibili con `docs/proto/omh.proto`.
//! Trasporto: frame `[lunghezza u32 big-endian][payload protobuf grezzo]`.
//! I numeri di tag devono rimanere identici a quelli del file .proto su entrambe
//! le piattaforme (PC Rust e telefono Kotlin).

use crate::error::Error;
use crate::Result;
use prost::Message;
use std::collections::HashMap;

/// Task AI supportati.
pub const TASK_CHAT: &str = "chat";
pub const TASK_SUMMARIZE: &str = "summarize";
pub const TASK_TRANSLATE: &str = "translate";
pub const TASK_REWRITE: &str = "rewrite";
pub const TASK_CALC: &str = "calc";
pub const TASK_CODE: &str = "code";

/// Lunghezza del campo lunghezza di un frame, in byte.
pub const FRAME_LEN_LEN: usize = 4;
/// Dimensione massima di un singolo frame (16 MiB).
pub const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

/// Messaggio di benvenuto: inviato per primo dopo l'apertura della connessione TCP.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct Hello {
    #[prost(bytes, tag = "1")]
    pub device_id: Vec<u8>,
    #[prost(bytes, tag = "2")]
    pub nonce: Vec<u8>,
    #[prost(string, tag = "3")]
    pub name: String,
    #[prost(string, tag = "4")]
    pub os: String,
}

/// Risposta di benvenuto: contiene la nonce e la chiave effimera X25519 del rispondente.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct HelloAck {
    #[prost(bytes, tag = "1")]
    pub nonce: Vec<u8>,
    #[prost(bytes, tag = "2")]
    pub ephemeral_pubkey: Vec<u8>,
    #[prost(string, tag = "3")]
    pub name: String,
    #[prost(string, tag = "4")]
    pub os: String,
}

/// Primo messaggio di pairing (inviato da chi inizia): chiave effimera + impegno sul SAS.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct PairRequest {
    #[prost(bytes, tag = "1")]
    pub ephemeral_pubkey: Vec<u8>,
    #[prost(bytes, tag = "2")]
    pub sas_commitment: Vec<u8>,
}

/// Risposta di pairing: chiave effimera + impegno sul SAS del rispondente.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct PairResponse {
    #[prost(bytes, tag = "1")]
    pub ephemeral_pubkey: Vec<u8>,
    #[prost(bytes, tag = "2")]
    pub sas_commitment: Vec<u8>,
}

/// Conferma del pairing: hash del SAS accettato dall'utente.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct PairConfirm {
    #[prost(bytes, tag = "1")]
    pub sas_confirm: Vec<u8>,
}

/// Esito del pairing.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct PairResult {
    #[prost(bool, tag = "1")]
    pub ok: bool,
    #[prost(string, tag = "2")]
    pub reason: String,
}

/// Richiesta di inferenza AI inviata al motore di calcolo.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct ComputeRequest {
    #[prost(string, tag = "1")]
    pub task_type: String,
    #[prost(bytes, tag = "2")]
    pub prompt: Vec<u8>,
    #[prost(map = "string, string", tag = "3")]
    pub params: HashMap<String, String>,
    #[prost(int64, tag = "4")]
    pub timeout_ms: i64,
}

/// Risposta di inferenza AI.
#[derive(Clone, PartialEq, Message)]
pub struct ComputeResponse {
    #[prost(string, tag = "1")]
    pub task_type: String,
    #[prost(bytes, tag = "2")]
    pub result: Vec<u8>,
    #[prost(int64, tag = "3")]
    pub tokens: i64,
    #[prost(double, tag = "4")]
    pub ms_per_token: f64,
    #[prost(string, tag = "5")]
    pub engine: String,
}

/// Misure di risorse di un dispositivo, inviate periodicamente all'altro.
#[derive(Clone, PartialEq, Message)]
pub struct Metrics {
    #[prost(int64, tag = "1")]
    pub ram_total_mb: i64,
    #[prost(int64, tag = "2")]
    pub ram_used_mb: i64,
    #[prost(double, tag = "3")]
    pub cpu_percent: f64,
    #[prost(int32, tag = "4")]
    pub battery_level: i32,
    #[prost(bool, tag = "5")]
    pub battery_charging: bool,
    #[prost(int32, tag = "6")]
    pub temperature_c: i32,
    #[prost(double, tag = "7")]
    pub conn_mbps: f64,
    #[prost(string, tag = "8")]
    pub device_id: String,
    #[prost(string, tag = "9")]
    pub os: String,
}

/// Stato della sessione inviato al PC per l'interfaccia.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct Status {
    #[prost(string, tag = "1")]
    pub mode: String,
    #[prost(bool, tag = "2")]
    pub phone_connected: bool,
    #[prost(string, tag = "3")]
    pub phone_id: String,
    #[prost(string, tag = "4")]
    pub active_model: String,
}

/// Richiesta di chiusura della connessione.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct Disconnect {}

/// Keep-alive con timestamp.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct Ping {
    #[prost(int64, tag = "1")]
    pub timestamp_ms: i64,
}

/// Risposta al keep-alive.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct Pong {
    #[prost(int64, tag = "1")]
    pub timestamp_ms: i64,
}

/// Codifica un messaggio protobuf in un frame pronto per la rete.
pub fn encode_frame<M: Message>(msg: &M) -> Vec<u8> {
    let mut payload = Vec::new();
    msg.encode(&mut payload)
        .expect("la codifica protobuf in un Vec non può fallire");
    let mut frame = Vec::with_capacity(FRAME_LEN_LEN + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    frame
}

/// Decodifica il payload di un frame da un buffer che può contenere frame parziali o multipli.
/// Restituisce `Ok(None)` se il frame non è ancora completo.
pub fn try_decode_frame(buf: &[u8]) -> Result<Option<(Vec<u8>, usize)>> {
    if buf.len() < FRAME_LEN_LEN {
        return Ok(None);
    }
    let len = u32::from_be_bytes(
        buf[0..4]
            .try_into()
            .map_err(|_| Error::Codec("lunghezza frame illeggibile".into()))?,
    ) as usize;
    if len > MAX_FRAME_LEN {
        return Err(Error::Codec(format!(
            "frame troppo grande: {len} byte (max {MAX_FRAME_LEN})"
        )));
    }
    if buf.len() < FRAME_LEN_LEN + len {
        return Ok(None);
    }
    Ok(Some((
        buf[FRAME_LEN_LEN..FRAME_LEN_LEN + len].to_vec(),
        FRAME_LEN_LEN + len,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn round_trip<M: Message + Clone + PartialEq + std::fmt::Debug + Default>(msg: &M) {
        let frame = encode_frame(msg);
        let (payload, _consumed) = try_decode_frame(&frame).unwrap().unwrap();
        let decoded: M = Message::decode(&payload[..]).unwrap();
        assert_eq!(msg, &decoded);
    }

    #[test]
    fn hello_round_trip() {
        round_trip(&Hello {
            device_id: b"dev-01".to_vec(),
            nonce: vec![1, 2, 3, 4],
            name: "Telefono".into(),
            os: "Android 14".into(),
        });
    }

    #[test]
    fn compute_request_round_trip() {
        let mut params = HashMap::new();
        params.insert("n_predict".into(), "128".into());
        params.insert("temperature".into(), "0.7".into());
        round_trip(&ComputeRequest {
            task_type: TASK_CHAT.into(),
            prompt: b"ciao mondo".to_vec(),
            params,
            timeout_ms: 30000,
        });
    }

    #[test]
    fn metrics_round_trip() {
        round_trip(&Metrics {
            ram_total_mb: 8192,
            ram_used_mb: 3072,
            cpu_percent: 42.5,
            battery_level: 78,
            battery_charging: true,
            temperature_c: 38,
            conn_mbps: 450.0,
            device_id: "dev-01".into(),
            os: "Android 14".into(),
        });
    }

    #[test]
    fn frame_codec_complete() {
        let frame = encode_frame(&Hello {
            device_id: b"d".to_vec(),
            nonce: vec![],
            name: "x".into(),
            os: "y".into(),
        });
        let (payload, consumed) = try_decode_frame(&frame).unwrap().unwrap();
        assert_eq!(consumed, frame.len());
        let _: Hello = Message::decode(&payload[..]).unwrap();
    }

    #[test]
    fn frame_codec_split_header() {
        let frame = encode_frame(&Hello {
            device_id: b"d".to_vec(),
            nonce: vec![],
            name: "x".into(),
            os: "y".into(),
        });
        assert!(try_decode_frame(&frame[..2]).unwrap().is_none());
        assert!(try_decode_frame(&frame[..frame.len() - 1])
            .unwrap()
            .is_none());
    }

    #[test]
    fn frame_codec_two_frames() {
        let f1 = encode_frame(&Ping { timestamp_ms: 1 });
        let f2 = encode_frame(&Pong { timestamp_ms: 2 });
        let mut buf = f1.clone();
        buf.extend_from_slice(&f2);
        let (p1, c1) = try_decode_frame(&buf).unwrap().unwrap();
        assert_eq!(p1, f1[4..].to_vec());
        let rest = &buf[c1..];
        let (p2, _) = try_decode_frame(rest).unwrap().unwrap();
        assert_eq!(p2, f2[4..].to_vec());
    }

    #[test]
    fn frame_codec_rejects_oversized() {
        let buf = [0xFF, 0xFF, 0xFF, 0xFF];
        let res = try_decode_frame(&buf);
        assert!(res.is_err());
    }
}
