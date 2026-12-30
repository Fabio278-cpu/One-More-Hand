package com.onemorehand

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.KeyPairGenerator
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.spec.PKCS8EncodedKeySpec
import java.security.spec.X509EncodedKeySpec
import java.util.concurrent.TimeUnit
import java.nio.charset.StandardCharsets
import kotlin.math.min
import javax.crypto.Mac
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * Primitivi crittografici del canale One More Hand.
 * Specchio esatto di `core/src/crypto.rs`:
 * - X25519 per lo scambio di chiavi effimere
 * - SAS a 6 cifre (SHA-256) per autenticare l'utente contro i MITM
 * - HKDF-SHA256 + AES-256-GCM per il canale cifrato
 */
object OmhCrypto {
    private const val DIGEST = "SHA-256"
    private const val HMAC = "HmacSHA256"
    private const val X25519 = "X25519"
    private const val AES_GCM = "AES/GCM/NoPadding"
    const val SAS_DIGITS: Int = 6

    /** Ordina due chiavi pubbliche in ordine canonico (lessicografico, byte unsigned) così che entrambi i lati del pairing calcolino lo stesso SAS e lo stesso sale HKDF indipendentemente dal ruolo. Specchio di `canonical_order` in `core/src/crypto.rs` (confronto `u8`). I byte di Kotlin sono `signed`, quindi si confrontano come `Int` con il bit alto mascherato. */
    private fun canonicalOrder(a: ByteArray, b: ByteArray): Pair<ByteArray, ByteArray> {
        val len = minOf(a.size, b.size)
        for (i in 0 until len) {
            val av = a[i].toInt() and 0xFF
            val bv = b[i].toInt() and 0xFF
            if (av != bv) return if (av < bv) Pair(a, b) else Pair(b, a)
        }
        return if (a.size <= b.size) Pair(a, b) else Pair(b, a)
    }

    private val RNG = SecureRandom()

    fun randomBytes(n: Int): ByteArray {
        val b = ByteArray(n)
        RNG.nextBytes(b)
        return b
    }

    fun sha256(data: ByteArray): ByteArray = MessageDigest.getInstance(DIGEST).digest(data)

    /**
     * 6 cifre del SAS da mostrare all'utente. L'ordine (shared, pkOurs, pkTheirs)
     * è identico per entrambi i dispositivi: il risultato coincide se e solo se
     * il segreto Diffie-Hellman è lo stesso (nessun attacco MITM).
     */
    fun sasDigits(shared: ByteArray, pkOurs: ByteArray, pkTheirs: ByteArray): Int {
        val (first, second) = canonicalOrder(pkOurs, pkTheirs)
        val d = sha256(shared + first + second + "OneMoreHand-SAS-v1".toByteArray(StandardCharsets.UTF_8))
        var n = (d[0].toInt() and 0xFF) or ((d[1].toInt() and 0xFF) shl 8) or
            ((d[2].toInt() and 0xFF) shl 16) or ((d[3].toInt() and 0xFF) shl 24)
        val unsigned = if (n < 0) n.toLong() + 0x1_0000_0000L else n.toLong()
        return (unsigned % 1_000_000).toInt()
    }

    fun sasFormat(n: Int): String = String.format("%06d", n)

    fun sasCommitment(sas: String): ByteArray =
        sha256("${sas}omh-commit".toByteArray(StandardCharsets.UTF_8))

    fun sasConfirm(sas: String): ByteArray =
        sha256("${sas}omh-confirm".toByteArray(StandardCharsets.UTF_8))

    /** Nonce fisso della sessione: primi 8 byte del segreto condiviso. */
    fun fixedNonce(shared: ByteArray): ByteArray = shared.copyOfRange(0, 8)

    /** Nuova coppia di chiavi effimere X25519. */
    fun generateKeyPair(): java.security.KeyPair =
        KeyPairGenerator.getInstance(X25519).generateKeyPair()

    /** Ricostruisce una chiave pubblica X25519 dai byte (usata per la chiave del peer). */
    fun publicFromBytes(bytes: ByteArray): java.security.PublicKey =
        KeyFactory.getInstance(X25519).generatePublic(X509EncodedKeySpec(bytes))

    /** Segreto Diffie-Hellman condiviso tra la nostra chiave privata e quella pubblica del peer. */
    fun sharedSecret(ourPrivate: java.security.PrivateKey, theirPublic: java.security.PublicKey): ByteArray {
        return KeyAgreement.getInstance(X25519).apply {
            init(ourPrivate)
            doPhase(theirPublic, true)
        }.generateSecret()
    }

    /** HKDF-SHA256: estrazione + espansione. */
    fun hkdfSha256(ikm: ByteArray, salt: ByteArray?, info: ByteArray, length: Int): ByteArray {
        val saltUsed = salt ?: ByteArray(32)
        val extract = Mac.getInstance(HMAC)
        extract.init(SecretKeySpec(saltUsed, HMAC))
        val prk = extract.doFinal(ikm)

        val out = ByteArray(length)
        var t = ByteArray(0)
        var counter = 1
        var pos = 0
        while (pos < length) {
            val mac = Mac.getInstance(HMAC)
            mac.init(SecretKeySpec(prk, HMAC))
            mac.update(t)
            mac.update(info)
            mac.update(counter.toByte())
            t = mac.doFinal()
            val n = min(length - pos, t.size)
            System.arraycopy(t, 0, out, pos, n)
            pos += n
            counter++
        }
        return out
    }

    /**
     * Chiave AES-256-GCM della sessione:
     * HKDF-SHA256(ikm=segretoDH, salt=pkOurs||pkTheirs, info="omh-channel-v1")
     */
    fun deriveSessionKey(shared: ByteArray, pkOurs: ByteArray, pkTheirs: ByteArray): ByteArray {
        // Sale HKDF con chiavi in ordine canonico: identico su entrambi i lati.
        val (first, second) = canonicalOrder(pkOurs, pkTheirs)
        val salt = first + second
        return hkdfSha256(shared, salt, "omh-channel-v1".toByteArray(StandardCharsets.UTF_8), 32)
    }

    fun aesGcmNonce(seq: Int, fixed: ByteArray): ByteArray {
        val n = ByteArray(12)
        ByteBuffer.wrap(n).order(ByteOrder.LITTLE_ENDIAN).apply {
            putInt(seq)
            put(fixed)
        }
        return n
    }

    /**
     * Cifra plaintext con AES-256-GCM. Restituisce ciphertext || tag (16 byte).
     * Identico a `crypto::encrypt` su Rust.
     */
    fun aesGcmEncrypt(key: ByteArray, seq: Int, fixed: ByteArray, plaintext: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(AES_GCM)
        val spec = GCMParameterSpec(128, aesGcmNonce(seq, fixed))
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), spec)
        return cipher.doFinal(plaintext)
    }

    /**
     * Decifra ciphertext || tag. Restituisce il plaintext.
     * Identico a `crypto::decrypt` su Rust.
     */
    fun aesGcmDecrypt(key: ByteArray, seq: Int, fixed: ByteArray, ctAndTag: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(AES_GCM)
        val spec = GCMParameterSpec(128, aesGcmNonce(seq, fixed))
        cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), spec)
        return cipher.doFinal(ctAndTag)
    }
}
