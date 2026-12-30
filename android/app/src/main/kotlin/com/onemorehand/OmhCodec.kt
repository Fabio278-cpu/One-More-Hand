package com.onemorehand

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.StandardCharsets

/**
 * Codec del protocollo One More Hand.
 * Wire-compatibile con `core/src/protocol.rs` e `docs/proto/omh.proto`:
 * frame = [lunghezza u32 big-endian][payload protobuf grezzo].
 * I numeri di campo (tag) sono identici su entrambe le piattaforme.
 */
object Proto {
    const val WIRE_VARINT = 0
    const val WIRE_FIXED64 = 1
    const val WIRE_BYTES = 2
    const val WIRE_FIXED32 = 5

    fun tag(field: Int, wire: Int) = (field shl 3) or wire

    fun encodeVarint(value: Long): ByteArray {
        val out = java.io.ByteArrayOutputStream()
        var v = value
        while (true) {
            var b = (v and 0x7F).toByte()
            v = v.ushr(7)
            if (v != 0L) b = (b.toInt() or 0x80).toByte()
            out.write(b.toInt())
            if (v == 0L) break
        }
        return out.toByteArray()
    }

    fun encodeBytes(field: Int, value: ByteArray): ByteArray =
        java.io.ByteArrayOutputStream().use { out ->
            out.write(tag(field, WIRE_BYTES))
            out.write(encodeVarint(value.size.toLong()))
            out.write(value)
            out.toByteArray()
        }

    fun encodeString(field: Int, value: String): ByteArray =
        encodeBytes(field, value.toByteArray(StandardCharsets.UTF_8))

    fun encodeInt64(field: Int, value: Long): ByteArray =
        java.io.ByteArrayOutputStream().use { out ->
            out.write(tag(field, WIRE_VARINT))
            out.write(encodeVarint(value))
            out.toByteArray()
        }

    fun encodeDouble(field: Int, value: Double): ByteArray =
        encodeFixed64(field, java.lang.Double.doubleToRawLongBits(value))

    fun encodeBool(field: Int, value: Boolean): ByteArray =
        java.io.ByteArrayOutputStream().use { out ->
            out.write(tag(field, WIRE_VARINT))
            out.write(encodeVarint(if (value) 1L else 0L))
            out.toByteArray()
        }

    fun encodeFixed64(field: Int, value: Long): ByteArray =
        java.io.ByteArrayOutputStream().use { out ->
            out.write(tag(field, WIRE_FIXED64))
            out.write(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(value).array())
            out.toByteArray()
        }

    fun encodeMapStringString(field: Int, map: Map<String, String>): ByteArray {
        val out = java.io.ByteArrayOutputStream()
        for ((k, v) in map) {
            val entry = encodeBytes(1, k.toByteArray(StandardCharsets.UTF_8)) +
                encodeBytes(2, v.toByteArray(StandardCharsets.UTF_8))
            out.write(tag(field, WIRE_BYTES))
            out.write(encodeVarint(entry.size.toLong()))
            out.write(entry)
        }
        return out.toByteArray()
    }

    class Parser internal constructor(private val buf: ByteArray, var pos: Int = 0) {
        fun readVarint(): Long {
            var result = 0L
            var shift = 0
            while (true) {
                val b = buf[pos].toInt() and 0xFF
                pos++
                result = result or (b and 0x7F).shl(shift).toLong()
                if (b and 0x80 == 0) return result
                shift += 7
            }
        }

        fun readTag(): Pair<Int, Int> {
            val t = readVarint()
            return Pair((t shr 3).toInt(), (t and 0x7).toInt())
        }

        fun readLengthDelimited(): ByteArray {
            val len = readVarint().toInt()
            val out = buf.copyOfRange(pos, pos + len)
            pos += len
            return out
        }

        fun readFixed64(): Long {
            val v = ByteBuffer.wrap(buf, pos, 8).order(ByteOrder.LITTLE_ENDIAN).getLong()
            pos += 8
            return v
        }

        fun readDouble(): Double = java.lang.Double.longBitsToDouble(readFixed64())

        fun hasMore(): Boolean = pos < buf.size
    }

    fun parse(buf: ByteArray): Parser = Parser(buf)
}

private fun skip(p: Proto.Parser, wire: Int) {
    when (wire) {
        Proto.WIRE_VARINT -> { p.readVarint() }
        Proto.WIRE_FIXED64 -> { p.readFixed64() }
        Proto.WIRE_BYTES -> { p.readLengthDelimited() }
        Proto.WIRE_FIXED32 -> { p.pos += 4 }
    }
}

// ---------------------------------------------------------------- messaggi

data class Hello(
    val deviceId: ByteArray,
    val nonce: ByteArray,
    val name: String,
    val os: String,
)

data class HelloAck(
    val nonce: ByteArray,
    val ephemeralPubkey: ByteArray,
    val name: String,
)

data class PairRequest(
    val ephemeralPubkey: ByteArray,
    val sasCommitment: ByteArray,
)

data class PairResponse(
    val ephemeralPubkey: ByteArray,
    val sasCommitment: ByteArray,
)

data class PairConfirm(
    val sasConfirm: ByteArray,
)

data class PairResult(
    val ok: Boolean,
    val reason: String,
)

data class ComputeRequest(
    val taskType: String,
    val prompt: ByteArray,
    val params: Map<String, String>,
    val timeoutMs: Long,
)

data class ComputeResponse(
    val taskType: String,
    val result: ByteArray,
    val tokens: Long,
    val msPerToken: Double,
    val engine: String,
)

data class Metrics(
    val ramTotalMb: Long,
    val ramUsedMb: Long,
    val cpuPercent: Double,
    val batteryLevel: Int,
    val batteryCharging: Boolean,
    val temperatureC: Int,
    val connMbps: Double,
    val deviceId: String,
    val os: String,
)

data class Status(
    val mode: String,
    val phoneConnected: Boolean,
    val phoneId: String,
    val activeModel: String,
)

class Disconnect

data class Ping(
    val timestampMs: Long,
)

data class Pong(
    val timestampMs: Long,
)

// ------------------------------------------------------------- serializzazione

fun encodeHello(m: Hello): ByteArray =
    Proto.encodeBytes(1, m.deviceId) + Proto.encodeBytes(2, m.nonce) +
        Proto.encodeString(3, m.name) + Proto.encodeString(4, m.os)

fun encodeHelloAck(m: HelloAck): ByteArray =
    Proto.encodeBytes(1, m.nonce) + Proto.encodeBytes(2, m.ephemeralPubkey) +
        Proto.encodeString(3, m.name)

fun encodePairRequest(m: PairRequest): ByteArray =
    Proto.encodeBytes(1, m.ephemeralPubkey) + Proto.encodeBytes(2, m.sasCommitment)

fun encodePairResponse(m: PairResponse): ByteArray =
    Proto.encodeBytes(1, m.ephemeralPubkey) + Proto.encodeBytes(2, m.sasCommitment)

fun encodePairConfirm(m: PairConfirm): ByteArray = Proto.encodeBytes(1, m.sasConfirm)

fun encodePairResult(m: PairResult): ByteArray =
    java.io.ByteArrayOutputStream().use { out ->
        out.write(Proto.tag(1, Proto.WIRE_VARINT))
        out.write(Proto.encodeVarint(if (m.ok) 1L else 0L))
        out.write(Proto.encodeString(2, m.reason))
        out.toByteArray()
    }

fun encodeComputeRequest(m: ComputeRequest): ByteArray =
    Proto.encodeString(1, m.taskType) +
        Proto.encodeBytes(2, m.prompt) +
        Proto.encodeMapStringString(3, m.params) +
        Proto.encodeInt64(4, m.timeoutMs)

fun encodeComputeResponse(m: ComputeResponse): ByteArray =
    Proto.encodeString(1, m.taskType) +
        Proto.encodeBytes(2, m.result) +
        Proto.encodeInt64(3, m.tokens) +
        Proto.encodeDouble(4, m.msPerToken) +
        Proto.encodeString(5, m.engine)

fun encodeMetrics(m: Metrics): ByteArray =
    Proto.encodeInt64(1, m.ramTotalMb) +
        Proto.encodeInt64(2, m.ramUsedMb) +
        Proto.encodeDouble(3, m.cpuPercent) +
        Proto.encodeInt64(4, m.batteryLevel.toLong()) +
        Proto.encodeBool(5, m.batteryCharging) +
        Proto.encodeInt64(6, m.temperatureC.toLong()) +
        Proto.encodeDouble(7, m.connMbps) +
        Proto.encodeString(8, m.deviceId) +
        Proto.encodeString(9, m.os)

fun encodeStatus(m: Status): ByteArray =
    Proto.encodeString(1, m.mode) +
        Proto.encodeBool(2, m.phoneConnected) +
        Proto.encodeString(3, m.phoneId) +
        Proto.encodeString(4, m.activeModel)

fun encodeDisconnect(): ByteArray = ByteArray(0)

fun encodePing(m: Ping): ByteArray = Proto.encodeInt64(1, m.timestampMs)
fun encodePong(m: Pong): ByteArray = Proto.encodeInt64(1, m.timestampMs)

// ------------------------------------------------------------- deserializzazione

fun decodeHello(buf: ByteArray): Hello {
    val p = Proto.parse(buf)
    var deviceId = ByteArray(0); var nonce = ByteArray(0); var name = ""; var os = ""
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        when {
            field == 1 && wire == Proto.WIRE_BYTES -> deviceId = p.readLengthDelimited()
            field == 2 && wire == Proto.WIRE_BYTES -> nonce = p.readLengthDelimited()
            field == 3 && wire == Proto.WIRE_BYTES -> name = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            field == 4 && wire == Proto.WIRE_BYTES -> os = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            else -> skip(p, wire)
        }
    }
    return Hello(deviceId, nonce, name, os)
}

fun decodeHelloAck(buf: ByteArray): HelloAck {
    val p = Proto.parse(buf)
    var nonce = ByteArray(0); var ephemeralPubkey = ByteArray(0); var name = ""
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        when {
            field == 1 && wire == Proto.WIRE_BYTES -> nonce = p.readLengthDelimited()
            field == 2 && wire == Proto.WIRE_BYTES -> ephemeralPubkey = p.readLengthDelimited()
            field == 3 && wire == Proto.WIRE_BYTES -> name = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            else -> skip(p, wire)
        }
    }
    return HelloAck(nonce, ephemeralPubkey, name)
}

fun decodePairRequest(buf: ByteArray): PairRequest {
    val p = Proto.parse(buf)
    var ephemeralPubkey = ByteArray(0); var sasCommitment = ByteArray(0)
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        when {
            field == 1 && wire == Proto.WIRE_BYTES -> ephemeralPubkey = p.readLengthDelimited()
            field == 2 && wire == Proto.WIRE_BYTES -> sasCommitment = p.readLengthDelimited()
            else -> skip(p, wire)
        }
    }
    return PairRequest(ephemeralPubkey, sasCommitment)
}

fun decodePairResponse(buf: ByteArray): PairResponse {
    val p = Proto.parse(buf)
    var ephemeralPubkey = ByteArray(0); var sasCommitment = ByteArray(0)
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        when {
            field == 1 && wire == Proto.WIRE_BYTES -> ephemeralPubkey = p.readLengthDelimited()
            field == 2 && wire == Proto.WIRE_BYTES -> sasCommitment = p.readLengthDelimited()
            else -> skip(p, wire)
        }
    }
    return PairResponse(ephemeralPubkey, sasCommitment)
}

fun decodePairConfirm(buf: ByteArray): PairConfirm {
    val p = Proto.parse(buf)
    var sasConfirm = ByteArray(0)
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        if (field == 1 && wire == Proto.WIRE_BYTES) sasConfirm = p.readLengthDelimited() else skip(p, wire)
    }
    return PairConfirm(sasConfirm)
}

fun decodePairResult(buf: ByteArray): PairResult {
    val p = Proto.parse(buf)
    var ok = false; var reason = ""
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        when {
            field == 1 && wire == Proto.WIRE_VARINT -> ok = p.readVarint() != 0L
            field == 2 && wire == Proto.WIRE_BYTES -> reason = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            else -> skip(p, wire)
        }
    }
    return PairResult(ok, reason)
}

fun decodeComputeRequest(buf: ByteArray): ComputeRequest {
    val p = Proto.parse(buf)
    var taskType = ""; var prompt = ByteArray(0); var params = mutableMapOf<String, String>(); var timeoutMs = 0L
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        when {
            field == 1 && wire == Proto.WIRE_BYTES -> taskType = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            field == 2 && wire == Proto.WIRE_BYTES -> prompt = p.readLengthDelimited()
            field == 3 && wire == Proto.WIRE_BYTES -> {
                val entryBytes = p.readLengthDelimited()
                val ep = Proto.parse(entryBytes)
                var key = ""; var value = ""
                while (ep.hasMore()) {
                    val (ef, ew) = ep.readTag()
                    when {
                        ef == 1 && ew == Proto.WIRE_BYTES -> key = String(ep.readLengthDelimited(), StandardCharsets.UTF_8)
                        ef == 2 && ew == Proto.WIRE_BYTES -> value = String(ep.readLengthDelimited(), StandardCharsets.UTF_8)
                        else -> skip(ep, ew)
                    }
                }
                params[key] = value
            }
            field == 4 && wire == Proto.WIRE_VARINT -> timeoutMs = p.readVarint()
            else -> skip(p, wire)
        }
    }
    return ComputeRequest(taskType, prompt, params, timeoutMs)
}

fun decodeComputeResponse(buf: ByteArray): ComputeResponse {
    val p = Proto.parse(buf)
    var taskType = ""; var result = ByteArray(0); var tokens = 0L; var msPerToken = 0.0; var engine = ""
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        when {
            field == 1 && wire == Proto.WIRE_BYTES -> taskType = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            field == 2 && wire == Proto.WIRE_BYTES -> result = p.readLengthDelimited()
            field == 3 && wire == Proto.WIRE_VARINT -> tokens = p.readVarint()
            field == 4 && wire == Proto.WIRE_FIXED64 -> msPerToken = p.readDouble()
            field == 5 && wire == Proto.WIRE_BYTES -> engine = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            else -> skip(p, wire)
        }
    }
    return ComputeResponse(taskType, result, tokens, msPerToken, engine)
}

fun decodeMetrics(buf: ByteArray): Metrics {
    val p = Proto.parse(buf)
    var ramTotalMb = 0L; var ramUsedMb = 0L; var cpuPercent = 0.0
    var batteryLevel = 0; var batteryCharging = false; var temperatureC = 0; var connMbps = 0.0
    var deviceId = ""; var os = ""
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        when {
            field == 1 && wire == Proto.WIRE_VARINT -> ramTotalMb = p.readVarint()
            field == 2 && wire == Proto.WIRE_VARINT -> ramUsedMb = p.readVarint()
            field == 3 && wire == Proto.WIRE_FIXED64 -> cpuPercent = p.readDouble()
            field == 4 && wire == Proto.WIRE_VARINT -> batteryLevel = p.readVarint().toInt()
            field == 5 && wire == Proto.WIRE_VARINT -> batteryCharging = p.readVarint() != 0L
            field == 6 && wire == Proto.WIRE_VARINT -> temperatureC = p.readVarint().toInt()
            field == 7 && wire == Proto.WIRE_FIXED64 -> connMbps = p.readDouble()
            field == 8 && wire == Proto.WIRE_BYTES -> deviceId = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            field == 9 && wire == Proto.WIRE_BYTES -> os = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            else -> skip(p, wire)
        }
    }
    return Metrics(ramTotalMb, ramUsedMb, cpuPercent, batteryLevel, batteryCharging, temperatureC, connMbps, deviceId, os)
}

fun decodeStatus(buf: ByteArray): Status {
    val p = Proto.parse(buf)
    var mode = ""; var phoneConnected = false; var phoneId = ""; var activeModel = ""
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        when {
            field == 1 && wire == Proto.WIRE_BYTES -> mode = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            field == 2 && wire == Proto.WIRE_VARINT -> phoneConnected = p.readVarint() != 0L
            field == 3 && wire == Proto.WIRE_BYTES -> phoneId = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            field == 4 && wire == Proto.WIRE_BYTES -> activeModel = String(p.readLengthDelimited(), StandardCharsets.UTF_8)
            else -> skip(p, wire)
        }
    }
    return Status(mode, phoneConnected, phoneId, activeModel)
}

fun decodePing(buf: ByteArray): Ping {
    val p = Proto.parse(buf)
    var ts = 0L
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        if (field == 1 && wire == Proto.WIRE_VARINT) ts = p.readVarint() else skip(p, wire)
    }
    return Ping(ts)
}

fun decodePong(buf: ByteArray): Pong {
    val p = Proto.parse(buf)
    var ts = 0L
    while (p.hasMore()) {
        val (field, wire) = p.readTag()
        if (field == 1 && wire == Proto.WIRE_VARINT) ts = p.readVarint() else skip(p, wire)
    }
    return Pong(ts)
}

// ------------------------------------------------------------- framing

fun encodeFrame(payload: ByteArray): ByteArray =
    ByteBuffer.allocate(4 + payload.size).order(ByteOrder.BIG_ENDIAN).putInt(payload.size).put(payload).array()

/** API compatibile con il resto dell'app; delega alle funzioni top-level del codec. */
object OmhCodec {
    fun encodeFrame(payload: ByteArray) = com.onemorehand.encodeFrame(payload)
    fun encodeHello(value: Hello) = com.onemorehand.encodeHello(value)
    fun encodeHelloAck(value: HelloAck) = com.onemorehand.encodeHelloAck(value)
    fun encodePairRequest(value: PairRequest) = com.onemorehand.encodePairRequest(value)
    fun encodePairResponse(value: PairResponse) = com.onemorehand.encodePairResponse(value)
    fun encodePairConfirm(value: PairConfirm) = com.onemorehand.encodePairConfirm(value)
    fun encodePairResult(value: PairResult) = com.onemorehand.encodePairResult(value)
    fun encodeComputeRequest(value: ComputeRequest) = com.onemorehand.encodeComputeRequest(value)
    fun encodeComputeResponse(value: ComputeResponse) = com.onemorehand.encodeComputeResponse(value)
    fun encodeMetrics(value: Metrics) = com.onemorehand.encodeMetrics(value)
    fun encodeMetrics(value: DeviceMetrics) = com.onemorehand.encodeMetrics(
        Metrics(
            ramTotalMb = value.ramTotalMb,
            ramUsedMb = value.ramUsedMb,
            cpuPercent = value.cpuPercent,
            batteryLevel = value.batteryLevelPercent,
            batteryCharging = value.batteryCharging,
            temperatureC = value.temperatureC,
            connMbps = value.connMbps,
            deviceId = value.deviceId,
            os = value.os,
        )
    )
    fun encodeStatus(value: Status) = com.onemorehand.encodeStatus(value)
    fun encodeDisconnect() = com.onemorehand.encodeDisconnect()
    fun encodePing(value: Ping) = com.onemorehand.encodePing(value)
    fun encodePong(value: Pong) = com.onemorehand.encodePong(value)

    fun decodeHello(payload: ByteArray) = com.onemorehand.decodeHello(payload)
    fun decodeHelloAck(payload: ByteArray) = com.onemorehand.decodeHelloAck(payload)
    fun decodePairRequest(payload: ByteArray) = com.onemorehand.decodePairRequest(payload)
    fun decodePairResponse(payload: ByteArray) = com.onemorehand.decodePairResponse(payload)
    fun decodePairConfirm(payload: ByteArray) = com.onemorehand.decodePairConfirm(payload)
    fun decodePairResult(payload: ByteArray) = com.onemorehand.decodePairResult(payload)
    fun decodeComputeRequest(payload: ByteArray) = com.onemorehand.decodeComputeRequest(payload)
    fun decodeComputeResponse(payload: ByteArray) = com.onemorehand.decodeComputeResponse(payload)
    fun decodeMetrics(payload: ByteArray) = com.onemorehand.decodeMetrics(payload)
    fun decodeStatus(payload: ByteArray) = com.onemorehand.decodeStatus(payload)
    fun decodePing(payload: ByteArray) = com.onemorehand.decodePing(payload)
    fun decodePong(payload: ByteArray) = com.onemorehand.decodePong(payload)
}

/**
 * Decodifica un frame da un buffer che può contenere frame parziali o multipli.
 * Restituisce (payload, byte consumuti) oppure null se il frame non è completo.
 */
fun tryFrame(buf: ByteArray): Pair<ByteArray, Int>? {
    if (buf.size < 4) return null
    val len = ByteBuffer.wrap(buf, 0, 4).order(ByteOrder.BIG_ENDIAN).getInt().toInt() and 0x7FFFFFFF
    if (len < 0 || len > 16 * 1024 * 1024) throw IllegalArgumentException("frame troppo grande: $len byte")
    if (buf.size < 4 + len) return null
    return Pair(buf.copyOfRange(4, 4 + len), 4 + len)
}
