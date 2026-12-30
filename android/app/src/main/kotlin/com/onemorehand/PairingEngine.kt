package com.onemorehand

import java.util.Arrays

/**
 * Macchina a stati del pairing sul telefono (specchio di `core/src/pairing.rs`).
 *
 * Flusso (telefono = chi inizia):
 * 1. invia Hello (device_id, nonce, nome, OS)
 * 2. riceve HelloAck (nonce + chiave pubblica X25519 del PC) -> calcola segreto DH e SAS -> invia PairRequest
 * 3. riceve PairResponse (impegno del PC sul SAS)
 * 4. l'utente confronta le 6 cifre del SAS su telefono e PC e preme Conferma
 * 5. scambio PairConfirm (SHA-256(SAS || "omh-confirm")) -> PairResult
 * Il canale AES-256-GCM si attiva solo dopo PairResult ok = true.
 */
enum class PairingState { Idle, KeysExchanged, SasDisplayed, Confirmed, Established, Failed }
enum class Role { Initiator, Responder }

class PairingEngine(val role: Role) {
    var state: PairingState = PairingState.Idle

    /** Chiave pubblica che inviamo al peer (32 byte). */
    val publicKey: ByteArray
        get() = keyPair.public.encoded

    /** Chiave privata (tenuta in memoria, mai inviata). */
    private val keyPair: java.security.KeyPair = OmhCrypto.generateKeyPair()

    var theirPublicKey: java.security.PublicKey? = null
    var shared: ByteArray? = null
    var sas: Int? = null
    var sasString: String? = null
    var ourCommitment: ByteArray? = null
    var theirCommitment: ByteArray? = null
    var confirmed = false
    var theirConfirmed = false
    var fixedNonce: ByteArray? = null
    var seq: Int = 0

    /** Primo messaggio del chi-inizia: Hello. */
    fun initiatorStart(deviceId: ByteArray, name: String, os: String): Hello {
        state = PairingState.KeysExchanged
        val nonce = OmhCrypto.randomBytes(32)
        return Hello(deviceId, nonce, name, os)
    }

    /** Rispondente riceve Hello: genera ephemeral e risponde HelloAck. */
    fun respondToHello(hello: Hello, deviceId: ByteArray, name: String, os: String): HelloAck {
        state = PairingState.KeysExchanged
        return HelloAck(OmhCrypto.randomBytes(32), publicKey, name)
    }

    /** Chi-inizia riceve HelloAck: calcola segreto condiviso e SAS, invia PairRequest. */
    fun handleHelloAck(ack: HelloAck): PairRequest {
        if (role != Role.Initiator) throw IllegalStateException("solo il chi-inizia gestisce HelloAck")
        theirPublicKey = OmhCrypto.publicFromBytes(ack.ephemeralPubkey)
        finishKeyExchange()
        val commitment = OmhCrypto.sasCommitment(sasString!!)
        ourCommitment = commitment
        state = PairingState.SasDisplayed
        return PairRequest(publicKey, commitment)
    }

    /** Rispondente riceve PairRequest: calcola segreto condiviso e SAS, invia PairResponse. */
    fun handlePairRequest(req: PairRequest): PairResponse {
        if (role != Role.Responder) throw IllegalStateException("solo il rispondente gestisce PairRequest")
        theirPublicKey = OmhCrypto.publicFromBytes(req.ephemeralPubkey)
        theirCommitment = req.sasCommitment
        finishKeyExchange()
        val commitment = OmhCrypto.sasCommitment(sasString!!)
        ourCommitment = commitment
        state = PairingState.SasDisplayed
        return PairResponse(publicKey, commitment)
    }

    /** Chi-inizia riceve PairResponse: memorizza l'impegno del peer. */
    fun handlePairResponse(resp: PairResponse) {
        if (role != Role.Initiator) throw IllegalStateException("solo il chi-inizia gestisce PairResponse")
        theirCommitment = resp.sasCommitment
        state = PairingState.SasDisplayed
    }

    private fun finishKeyExchange() {
        val their = theirPublicKey
            ?: throw IllegalStateException("chi pubblica del peer mancante")
        val sharedSecret = OmhCrypto.sharedSecret(keyPair.private, their)
        shared = sharedSecret
        val sasDigits = OmhCrypto.sasDigits(sharedSecret, publicKey, their.encoded)
        sas = sasDigits
        sasString = OmhCrypto.sasFormat(sasDigits)
        fixedNonce = OmhCrypto.fixedNonce(sharedSecret)
    }

    /** L'utente ha confrontato il SAS e ha premuto Conferma. */
    fun userConfirmed() {
        confirmed = true
        if (state == PairingState.SasDisplayed) state = PairingState.Confirmed
    }

    /** Costruisce PairConfirm se il SAS è stato confermato localmente. */
    fun confirmMessage(): PairConfirm? {
        val sas = sasString ?: return null
        if (!confirmed) return null
        return PairConfirm(OmhCrypto.sasConfirm(sas))
    }

    /** Riceve PairConfirm dal peer e lo verifica contro il SAS locale. */
    fun handlePairConfirm(confirm: PairConfirm): Boolean {
        val sas = sasString
            ?: throw IllegalStateException("SAS non calcolato: impossibile verificare la conferma")
        val expected = OmhCrypto.sasConfirm(sas)
        if (Arrays.equals(confirm.sasConfirm, expected)) {
            theirConfirmed = true
            if (confirmed && theirConfirmed) state = PairingState.Established
            return true
        } else {
            state = PairingState.Failed
            return false
        }
    }

    /** Costruisce PairResult. Esito positivo solo se entrambe le parti hanno confermato. */
    fun result(ok: Boolean): PairResult {
        val reason = if (ok) {
            if (state == PairingState.Established)
                "Abbinamento riuscito. Canale cifrato attivo."
            else "Abbinamento non completato."
        } else {
            "Abbinamento rifiutato dall'utente."
        }
        return PairResult(ok, reason)
    }

    /** Chiavi di sessione per AES-256-GCM, disponibili dopo l'esito positivo. */
    fun sessionKeys(): Pair<ByteArray, ByteArray>? {
        if (state != PairingState.Established) return null
        val shared = shared ?: return null
        val fixed = fixedNonce ?: OmhCrypto.fixedNonce(shared)
        return Pair(shared, fixed)
    }

    fun nextSeq(): Int {
        val s = seq
        seq = if (seq == Int.MAX_VALUE) 0 else seq + 1
        return s
    }
}
