//! Cifratura del canale e pairing sicuro.
//!
//! Handshake (simmetrico, resistente a MITM tramite confronto SAS dell'utente):
//! 1. chi genera invia `Hello` (device_id, nonce casuale, nome, OS);
//! 2. il rispondente genera la propria coppia X25519 e risponde `HelloAck`;
//! 3. chi inizia calcola il segreto DH, deriva il SAS (6 cifre) e invia
//!    `PairRequest` con chiave pubblica + impegno `SHA-256(SAS || "omh-commit")`;
//! 4. il rispondente fa lo stesso e risponde `PairResponse`;
//! 5. l'utente confronta le 6 cifre su entrambi i dispositivi e conferma;
//! 6. scambio di `PairConfirm` (`SHA-256(SAS || "omh-confirm")`) e infine `PairResult`.
//!
//! Dopo il pairing, ogni frame viene cifrato con AES-256-GCM e nonce
//! `[sequenza u32 little-endian][nonce fisso 8 byte derivate dal segreto]`.

use aes_gcm::{AeadInPlace, Aes256Gcm, KeyInit};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::error::Error;
use crate::Result;

/// Numero di cifre del SAS mostrato all'utente.
pub const SAS_DIGITS: u32 = 6;

/// Chiave effimera X25519 di una sessione.
#[derive(Clone)]
pub struct Ephemeral {
    pub secret: StaticSecret,
    pub public: PublicKey,
}

impl Ephemeral {
    /// Genera una nuova coppia effimera con il PRNG di sistema.
    pub fn new() -> Self {
        let secret = StaticSecret::random();
        let public = PublicKey::from(&secret);
        Self { secret, public }
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        self.public.to_bytes()
    }
}

impl Default for Ephemeral {
    fn default() -> Self {
        Self::new()
    }
}

/// Calcola il segreto Diffie-Hellman condiviso.
pub fn shared_secret(our: &StaticSecret, their: &PublicKey) -> [u8; 32] {
    our.diffie_hellman(their).to_bytes()
}

/// Deriva la chiave AES-256-GCM della sessione da HKDF-SHA256.
pub fn derive_session_key(
    shared: &[u8; 32],
    pk_ours: &[u8; 32],
    pk_theirs: &[u8; 32],
) -> Result<Aes256Gcm> {
    // Sale HKDF con chiavi in ordine canonico: identico su entrambi i lati.
    let (first, second) = canonical_order(pk_ours, pk_theirs);
    let mut salt = first.to_vec();
    salt.extend_from_slice(second);
    let hk = Hkdf::<Sha256>::new(Some(&salt), shared);
    let mut okm = [0u8; 32];
    hk.expand(b"omh-channel-v1", &mut okm)
        .map_err(|e| Error::Crypto(format!("HKDF expand: {e}")))?;
    Aes256Gcm::new_from_slice(&okm)
        .map_err(|e| Error::Crypto(format!("chiave AES non valida: {e}")))
}

/// Ordina due chiavi pubbliche in ordine canonico (lessicografico) così che
/// entrambi i lati del pairing calcolino lo stesso SAS e lo stesso sale HKDF
/// indipendentemente da chi è "chi-inizia" e chi "rispondente".
fn canonical_order<'a>(a: &'a [u8; 32], b: &'a [u8; 32]) -> (&'a [u8; 32], &'a [u8; 32]) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

/// Calcola le 6 cifre del SAS da mostrare all'utente su entrambi i dispositivi.
/// Le chiavi pubbliche vengono ordinate in modo canonico prima dell'hash, così
/// il risultato coincide su entrambi i lati se (e solo se) il segreto DH è lo
/// stesso (nessun MITM), indipendentemente dal ruolo di ciascuna parte.
pub fn sas_digits(shared: &[u8; 32], pk_ours: &[u8; 32], pk_theirs: &[u8; 32]) -> u32 {
    let (first, second) = canonical_order(pk_ours, pk_theirs);
    let mut h = Sha256::new();
    h.update(shared);
    h.update(first);
    h.update(second);
    h.update(b"OneMoreHand-SAS-v1");
    let digest = h.finalize();
    u32::from_le_bytes(digest[0..4].try_into().unwrap()) % 1_000_000
}

/// Formatta il SAS come stringa di 6 cifre (es. `042173`).
pub fn sas_format(n: u32) -> String {
    format!("{:06}", n)
}

/// Impegno sul SAS: inviato prima di rivelare il SAS, per impedire a una parte
/// di adattare il proprio SAS dopo aver visto quello dell'altra.
pub fn sas_commitment(sas: &str) -> Vec<u8> {
    Sha256::digest(format!("{sas}{}", "omh-commit")).to_vec()
}

/// Conferma del SAS: inviata dopo che l'utente ha confermato.
pub fn sas_confirm(sas: &str) -> Vec<u8> {
    Sha256::digest(format!("{sas}{}", "omh-confirm")).to_vec()
}

/// Cifra `plaintext` restituendo `ciphertext || tag` (16 byte di tag).
/// Il nonce e' `[seq u32 LE][fixed 8 byte]`.
pub fn encrypt(aead: &Aes256Gcm, seq: u32, fixed: &[u8; 8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut n = [0u8; 12];
    n[0..4].copy_from_slice(&seq.to_le_bytes());
    n[4..12].copy_from_slice(fixed);
    let nonce = cipher::generic_array::GenericArray::from_slice(&n);
    let mut ct = plaintext.to_vec();
    // encrypt_in_place richiede capacità per plaintext + tag GCM (16 byte):
    // plaintext.to_vec() ha capacità == len, quindi riserviamo spazio extra.
    ct.reserve(16);
    aead.encrypt_in_place(nonce, &[], &mut ct)
        .map_err(|e| Error::Crypto(format!("cifratura AES-GCM fallita: {e}")))?;
    Ok(ct)
}

/// Decifra `ciphertext || tag` restituendo il plaintext.
pub fn decrypt(aead: &Aes256Gcm, seq: u32, fixed: &[u8; 8], ciphertext: &[u8]) -> Result<Vec<u8>> {
    let mut n = [0u8; 12];
    n[0..4].copy_from_slice(&seq.to_le_bytes());
    n[4..12].copy_from_slice(fixed);
    let nonce = cipher::generic_array::GenericArray::from_slice(&n);
    let mut buf = ciphertext.to_vec();
    // decrypt_in_place di aead 0.5 trunca già il buffer alla lunghezza del
    // plaintext (tag rimosso): non va fatta un'ulteriore truncate.
    aead.decrypt_in_place(nonce, &[], &mut buf).map_err(|_| {
        Error::Crypto("tag di autenticazione non valido (frame alterato o chiave diversa)".into())
    })?;
    Ok(buf)
}

/// Nonce fisso della sessione: primi 8 byte del segreto condiviso.
pub fn fixed_nonce(shared: &[u8; 32]) -> [u8; 8] {
    let mut n = [0u8; 8];
    n.copy_from_slice(&shared[0..8]);
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_secret_matches_both_sides() {
        let a = Ephemeral::new();
        let b = Ephemeral::new();
        let sab = shared_secret(&a.secret, &b.public);
        let sba = shared_secret(&b.secret, &a.public);
        assert_eq!(sab, sba);
    }

    #[test]
    fn sas_matches_both_sides() {
        let a = Ephemeral::new();
        let b = Ephemeral::new();
        let s = shared_secret(&a.secret, &b.public);
        let sas_a = sas_digits(&s, &a.public_bytes(), &b.public_bytes());
        let sas_b = sas_digits(&s, &b.public_bytes(), &a.public_bytes());
        assert_eq!(sas_a, sas_b);
    }

    #[test]
    fn sas_format_is_six_digits() {
        assert_eq!(sas_format(7), "000007");
        assert_eq!(sas_format(999999), "999999");
    }

    #[test]
    fn encrypt_decrypt_round_trip() {
        let shared = [42u8; 32];
        let key = derive_session_key(&shared, &shared, &shared).unwrap();
        let fixed = fixed_nonce(&shared);
        let plaintext = b"prova di cifratura One More Hand";
        let ct = encrypt(&key, 0, &fixed, plaintext).unwrap();
        assert_ne!(ct, plaintext);
        let pt = decrypt(&key, 0, &fixed, &ct).unwrap();
        assert_eq!(&pt, plaintext);
    }

    #[test]
    fn tampered_ciphertext_fails() {
        let shared = [7u8; 32];
        let key = derive_session_key(&shared, &shared, &shared).unwrap();
        let fixed = fixed_nonce(&shared);
        let mut ct = encrypt(&key, 3, &fixed, b"dati").unwrap();
        let last = ct.len() - 5;
        ct[last] ^= 0xFF; // corrompi un byte del testo cifrato (non il tag)
        assert!(decrypt(&key, 3, &fixed, &ct).is_err());
    }

    #[test]
    fn wrong_sequence_number_fails() {
        let shared = [9u8; 32];
        let key = derive_session_key(&shared, &shared, &shared).unwrap();
        let fixed = fixed_nonce(&shared);
        let ct = encrypt(&key, 1, &fixed, b"dati").unwrap();
        assert!(decrypt(&key, 2, &fixed, &ct).is_err());
    }

    #[test]
    fn sas_commitment_and_confirm_differ() {
        let sas = "123456";
        assert_ne!(sas_commitment(sas), sas_confirm(sas));
    }

    #[test]
    fn ephemeral_keys_are_random() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..64 {
            let e = Ephemeral::new();
            assert!(seen.insert(e.public_bytes()));
        }
    }
}
