//! Macchina a stati del pairing sicuro.
//!
//! Questa è l'implementazione di riferimento (Rust). Sul telefono Android la
//! stessa logica è specchiata in Kotlin (`PairingEngine.kt`) sui medesimi
//! messaggi protobuf e numeri di tag di `docs/proto/omh.proto`.
//!
//! Flusso:
//! 1. chi inizia invia `Hello` (device_id, nonce, nome, OS);
//! 2. il rispondente risponde `HelloAck` con la propria chiave pubblica X25519;
//! 3. chi inizia calcola segreto DH + SAS e invia `PairRequest` con chiave
//!    pubblica e impegno `SHA-256(SAS || "omh-commit")`;
//! 4. il rispondente fa lo stesso e risponde `PairResponse`;
//! 5. l'utente confronta le 6 cifre del SAS su entrambi i dispositivi;
//! 6. scambio di `PairConfirm` (`SHA-256(SAS || "omh-confirm")`) e infine
//!    `PairResult { ok, reason }`.
//! Il canale cifrato (AES-256-GCM) viene attivato solo dopo `PairResult ok = true`.

use crate::crypto::{self, Ephemeral};
use crate::error::Error;
use crate::protocol::{self, Hello, HelloAck, PairConfirm, PairRequest, PairResponse, PairResult};
use crate::Result;
use x25519_dalek::PublicKey;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PairingState {
    Idle,
    KeysExchanged,
    SasDisplayed,
    Confirmed,
    Established,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// Chi apre la connessione e invia il primo `Hello` (solitamente il telefono).
    Initiator,
    /// Chi ascolta e risponde con `HelloAck` (solitamente il PC).
    Responder,
}

pub struct Pairing {
    pub state: PairingState,
    pub role: Role,
    pub our: Ephemeral,
    pub their_pubkey: Option<PublicKey>,
    pub their_nonce: Option<Vec<u8>>,
    pub shared: Option<[u8; 32]>,
    pub sas: Option<u32>,
    pub sas_string: Option<String>,
    pub our_commitment: Option<Vec<u8>>,
    pub their_commitment: Option<Vec<u8>>,
    pub confirmed: bool,
    pub their_confirmed: bool,
    pub fixed_nonce: Option<[u8; 8]>,
    pub seq: u32,
}

impl Pairing {
    pub fn new(role: Role) -> Self {
        Self {
            state: PairingState::Idle,
            role,
            our: Ephemeral::new(),
            their_pubkey: None,
            their_nonce: None,
            shared: None,
            sas: None,
            sas_string: None,
            our_commitment: None,
            their_commitment: None,
            confirmed: false,
            their_confirmed: false,
            fixed_nonce: None,
            seq: 0,
        }
    }

    /// Primo messaggio del chi-inizia: genera nonce ed ephemeral, restituisce `Hello`.
    pub fn initiator_start(
        &mut self,
        device_id: Vec<u8>,
        name: String,
        os: String,
    ) -> protocol::Hello {
        self.state = PairingState::KeysExchanged;
        protocol::Hello {
            device_id,
            nonce: rand::random::<[u8; 32]>().to_vec(),
            name,
            os,
        }
    }

    /// Rispondente riceve `Hello`, genera la propria ephemeral e restituisce `HelloAck`.
    pub fn respond_to_hello(
        &mut self,
        hello: &Hello,
        _device_id: Vec<u8>,
        name: String,
        os: String,
    ) -> HelloAck {
        self.their_nonce = Some(hello.nonce.clone());
        self.state = PairingState::KeysExchanged;
        HelloAck {
            nonce: rand::random::<[u8; 32]>().to_vec(),
            ephemeral_pubkey: self.our.public_bytes().to_vec(),
            name,
            os,
        }
    }

    /// Chi-inizia riceve `HelloAck`: calcola segreto condiviso e SAS, restituisce `PairRequest`.
    pub fn handle_hello_ack(&mut self, ack: &HelloAck, _device_id: Vec<u8>) -> Result<PairRequest> {
        if self.role != Role::Initiator {
            return Err(Error::Pairing(
                "il chi-inizia non può ricevere HelloAck due volte".into(),
            ));
        }
        let their_pubkey = {
            let bytes: [u8; 32] = <[u8; 32]>::try_from(ack.ephemeral_pubkey.as_slice())
                .map_err(|_| Error::Pairing("chi pubblica del peer non valida".into()))?;
            PublicKey::from(bytes)
        };
        self.their_pubkey = Some(their_pubkey);
        self.finish_key_exchange()?;
        let commitment = crypto::sas_commitment(self.sas_string.as_ref().unwrap());
        self.our_commitment = Some(commitment.clone());
        self.state = PairingState::SasDisplayed;
        Ok(PairRequest {
            ephemeral_pubkey: self.our.public_bytes().to_vec(),
            sas_commitment: commitment,
        })
    }

    /// Rispondente riceve `PairRequest`: calcola segreto condiviso e SAS, restituisce `PairResponse`.
    pub fn handle_pair_request(
        &mut self,
        req: &PairRequest,
        _device_id: Vec<u8>,
    ) -> Result<PairResponse> {
        if self.role != Role::Responder {
            return Err(Error::Pairing(
                "il rispondente non può ricevere PairRequest da sé stesso".into(),
            ));
        }
        let their_pubkey = {
            let bytes: [u8; 32] = <[u8; 32]>::try_from(req.ephemeral_pubkey.as_slice())
                .map_err(|_| Error::Pairing("chi pubblica del peer non valida".into()))?;
            PublicKey::from(bytes)
        };
        self.their_pubkey = Some(their_pubkey);
        self.their_commitment = Some(req.sas_commitment.clone());
        self.finish_key_exchange()?;
        let commitment = crypto::sas_commitment(self.sas_string.as_ref().unwrap());
        self.our_commitment = Some(commitment.clone());
        self.state = PairingState::SasDisplayed;
        Ok(PairResponse {
            ephemeral_pubkey: self.our.public_bytes().to_vec(),
            sas_commitment: commitment,
        })
    }

    /// Chi-inizia riceve `PairResponse`: memorizza l'impegno del peer.
    pub fn handle_pair_response(&mut self, resp: &PairResponse) -> Result<()> {
        if self.role != Role::Initiator {
            return Err(Error::Pairing(
                "solo il chi-inizia riceve PairResponse".into(),
            ));
        }
        self.their_commitment = Some(resp.sas_commitment.clone());
        self.state = PairingState::SasDisplayed;
        Ok(())
    }

    /// Calcola segreto DH, SAS (stringa formattata) e nonce fisso della sessione.
    fn finish_key_exchange(&mut self) -> Result<()> {
        let their = self
            .their_pubkey
            .ok_or_else(|| Error::Pairing("chi pubblica del peer mancante".into()))?;
        let shared = crypto::shared_secret(&self.our.secret, &their);
        let sas = crypto::sas_digits(&shared, &self.our.public_bytes(), &their.to_bytes());
        self.shared = Some(shared);
        self.sas = Some(sas);
        self.sas_string = Some(crypto::sas_format(sas));
        self.fixed_nonce = Some(crypto::fixed_nonce(&shared));
        Ok(())
    }

    /// L'utente ha confrontato il SAS e ha premuto Conferma.
    pub fn user_confirmed(&mut self) {
        self.confirmed = true;
        if self.state == PairingState::SasDisplayed {
            self.state = PairingState::Confirmed;
        }
    }

    /// Costruisce `PairConfirm` se il SAS è stato confermato localmente.
    pub fn confirm_message(&self) -> Option<PairConfirm> {
        let sas = self.sas_string.as_ref()?;
        if !self.confirmed {
            return None;
        }
        Some(PairConfirm {
            sas_confirm: crypto::sas_confirm(sas),
        })
    }

    /// Riceve `PairConfirm` dal peer e lo verifica contro il SAS locale.
    pub fn handle_pair_confirm(&mut self, confirm: &PairConfirm) -> Result<bool> {
        let sas = self.sas_string.as_ref().ok_or_else(|| {
            Error::Pairing("SAS non calcolato: impossibile verificare la conferma".to_string())
        })?;
        let expected = crypto::sas_confirm(sas);
        if confirm.sas_confirm == expected {
            self.their_confirmed = true;
            if self.confirmed && self.their_confirmed {
                self.state = PairingState::Established;
            }
            Ok(true)
        } else {
            self.state = PairingState::Failed;
            Ok(false)
        }
    }

    /// Costruisce `PairResult`. L'esito è positivo solo se entrambe le parti hanno confermato.
    pub fn result(&self, ok: bool) -> PairResult {
        let reason = if ok {
            if self.state == PairingState::Established {
                "Abbinamento riuscito. Canale cifrato attivo.".into()
            } else {
                "Abbinamento non completato.".into()
            }
        } else {
            "Abbinamento rifiutato dall'utente.".into()
        };
        PairResult { ok, reason }
    }

    /// Chiavi di sessione per il canale AES-256-GCM, disponibili dopo l'esito positivo.
    pub fn session_keys(&self) -> Option<([u8; 32], [u8; 8])> {
        if self.state != PairingState::Established {
            return None;
        }
        Some((self.shared?, self.fixed_nonce?))
    }

    /// Prossimo numero di sequenza per il nonce dei frame cifrati.
    pub fn next_seq(&mut self) -> u32 {
        let s = self.seq;
        self.seq = s.wrapping_add(1);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_hello() -> Hello {
        Hello {
            device_id: b"tel-01".to_vec(),
            nonce: vec![1; 32],
            name: "Telefono".into(),
            os: "Android 14".into(),
        }
    }

    #[test]
    fn full_exchange_establishes_session() {
        let mut phone = Pairing::new(Role::Initiator);
        let mut pc = Pairing::new(Role::Responder);

        // 1. telefono -> PC: Hello
        let hello =
            phone.initiator_start(b"tel-01".to_vec(), "Telefono".into(), "Android 14".into());

        // 2. PC -> telefono: HelloAck
        let ack = pc.respond_to_hello(&hello, b"pc-01".to_vec(), "PC".into(), "Windows".into());

        // 3. telefono -> PC: PairRequest
        let req = phone.handle_hello_ack(&ack, b"tel-01".to_vec()).unwrap();

        // 4. PC -> telefono: PairResponse
        let resp = pc.handle_pair_request(&req, b"pc-01".to_vec()).unwrap();

        // 5. telefono riceve PairResponse
        phone.handle_pair_response(&resp).unwrap();

        // SAS deve coincidere su entrambi i lati
        assert_eq!(phone.sas_string, pc.sas_string);
        assert!(phone.sas.is_some());

        // 6. conferma utente su entrambi i lati
        phone.user_confirmed();
        pc.user_confirmed();

        // 7. scambio PairConfirm
        let cf_phone = phone.confirm_message().unwrap();
        let cf_pc = pc.confirm_message().unwrap();
        assert!(pc.handle_pair_confirm(&cf_phone).unwrap());
        assert!(phone.handle_pair_confirm(&cf_pc).unwrap());

        assert_eq!(phone.state, PairingState::Established);
        assert_eq!(pc.state, PairingState::Established);

        // chiavi di sessione derivate e identiche
        let (ks, ns) = phone.session_keys().unwrap();
        let (kp, np) = pc.session_keys().unwrap();
        assert_eq!(ks, kp);
        assert_eq!(ns, np);
    }

    #[test]
    fn wrong_confirm_fails_pairing() {
        let mut phone = Pairing::new(Role::Initiator);
        let mut pc = Pairing::new(Role::Responder);

        let hello = phone.initiator_start(b"t".to_vec(), "t".into(), "o".into());
        let ack = pc.respond_to_hello(&hello, b"p".to_vec(), "p".into(), "o".into());
        let req = phone.handle_hello_ack(&ack, b"t".to_vec()).unwrap();
        let resp = pc.handle_pair_request(&req, b"p".to_vec()).unwrap();
        phone.handle_pair_response(&resp).unwrap();

        phone.user_confirmed();
        pc.user_confirmed();

        // confirm contraffatto
        let fake = PairConfirm {
            sas_confirm: vec![0; 32],
        };
        assert!(!pc.handle_pair_confirm(&fake).unwrap());
        assert_eq!(pc.state, PairingState::Failed);
    }

    #[test]
    fn sas_is_six_digits() {
        let mut phone = Pairing::new(Role::Initiator);
        let mut pc = Pairing::new(Role::Responder);
        let hello = phone.initiator_start(b"t".to_vec(), "t".into(), "o".into());
        let ack = pc.respond_to_hello(&hello, b"p".to_vec(), "p".into(), "o".into());
        let req = phone.handle_hello_ack(&ack, b"t".to_vec()).unwrap();
        let resp = pc.handle_pair_request(&req, b"p".to_vec()).unwrap();
        phone.handle_pair_response(&resp).unwrap();
        let s = phone.sas_string.as_ref().unwrap();
        assert_eq!(s.len(), 6);
        assert!(s.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn no_keys_before_established() {
        let p = Pairing::new(Role::Initiator);
        assert!(p.session_keys().is_none());
    }
}
