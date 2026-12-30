//! Scoperta PC in rete locale (Wi-Fi) tramite beacon UDP.
//!
//! Il PC trasmette periodicamente un datagramma UDP di annuncio sulla subnet
//! locale: `OMH-BEACON|<device_id>|<pc_name>|<tcp_port>`.
//! Un telefono in Wi-Fi può riceverlo e popolare automaticamente l'indirizzo
//! di connessione, senza dover inserire l'IP a mano.
//!
//! Porta beacon: 8765 (diversa dalla porta TCP di comando 8764, per non confliggere).

use omh_core::error::Error;
use omh_core::Result;
use std::net::{Ipv4Addr, SocketAddrV4};
use tokio::net::UdpSocket;
use tokio::time::{interval, Duration};

/// Porta UDP usata per il beacon di scoperta Wi-Fi.
pub const BEACON_PORT: u16 = 8765;

/// Intervallo tra due beacon (secondi).
pub const BEACON_INTERVAL_SECS: u64 = 5;

/// Payload del beacon: `OMH-BEACON|<device_id>|<pc_name>|<tcp_port>`.
fn beacon_payload(device_id: &str, pc_name: &str, tcp_port: u16) -> String {
    format!("OMH-BEACON|{device_id}|{pc_name}|{tcp_port}")
}

/// Beacon UDP: trasmette periodicamente l'identità del PC in rete locale.
pub struct WifiBeacon {
    sock: UdpSocket,
}

impl WifiBeacon {
    /// Crea il socket UDP e lo prepara per l'invio broadcast.
    pub async fn new(bind_port: u16) -> Result<Self> {
        let addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, bind_port);
        let sock = UdpSocket::bind(addr)
            .await
            .map_err(|e| Error::Model(format!("bind beacon UDP {bind_port}: {e}")))?;
        sock.set_broadcast(true)
            .map_err(|e| Error::Model(format!("set_broadcast beacon: {e}")))?;
        Ok(Self { sock })
    }

    /// Trasmette beacon indefinitamente ogni `BEACON_INTERVAL_SECS`.
    /// Il task termina quando il `JoinHandle` viene abortito dal chiamante.
    pub async fn run(
        &self,
        device_id: &str,
        pc_name: &str,
        tcp_port: u16,
    ) -> Result<()> {
        let broadcast = SocketAddrV4::new(Ipv4Addr::new(255, 255, 255, 255), BEACON_PORT);
        let payload = beacon_payload(device_id, pc_name, tcp_port);
        let mut tick = interval(Duration::from_secs(BEACON_INTERVAL_SECS));
        loop {
            tick.tick().await;
            let _ = self
                .sock
                .send_to(payload.as_bytes(), broadcast)
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beacon_payload_format() {
        let p = beacon_payload("pc-abc123", "Ufficio", 8764);
        assert!(p.starts_with("OMH-BEACON|pc-abc123|Ufficio|8764"));
        assert_eq!(p.split('|').count(), 4);
    }
}
