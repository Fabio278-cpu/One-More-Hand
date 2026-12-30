package com.onemorehand

import android.os.Handler
import android.os.Looper
import java.io.IOException
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.concurrent.thread

/**
 * Client TCP verso il PC.
 * I frame inviati/ricevuti seguono lo spec di `OmhCodec.tryFrame`/`encodeFrame`.
 * Tutti i callback vengono eseguiti sul thread principale (Handler).
 */
class TcpClient(
    private val host: String,
    private val port: Int,
    private val callbacks: Callbacks,
) {

    interface Callbacks {
        fun onConnected()
        fun onDisconnected()
        fun onFrame(payload: ByteArray)
        fun onError(msg: String)
    }

    private val mainHandler = Handler(Looper.getMainLooper())
    private val socket = Socket()
    private var outWriter: java.io.OutputStream? = null
    private val outQueue = java.util.ArrayDeque<ByteArray>()
    private val outMonitor = Any()
    private var running = false

    fun connect() {
        thread(name = "omh-tcp-connect") {
            try {
                socket.connect(java.net.InetSocketAddress(host, port), 5000)
                outWriter = socket.outputStream
                running = true
                mainHandler.post { callbacks.onConnected() }
                thread(name = "omh-tcp-write") { writeLoop() }
                readLoop()
            } catch (e: IOException) {
                running = false
                mainHandler.post { callbacks.onError("connessione fallita: ${e.message}") }
            } finally {
                running = false
                mainHandler.post { callbacks.onDisconnected() }
            }
        }
    }

    /** Mette in coda un frame già incodificato (es. output di OmhCodec.encodeFrame). */
    fun send(frame: ByteArray) {
        synchronized(outMonitor) {
            outQueue.addLast(frame)
            outMonitor.notifyAll()
        }
    }

    fun close() {
        running = false
        try { socket.close() } catch (_: Exception) {}
    }

    private fun readLoop() {
        thread(name = "omh-tcp-read") {
            var buffer = ByteArray(0)
            try {
                val input = socket.inputStream
                while (running) {
                    // legge l'intestazione (4 byte)
                    val header = ByteArray(4)
                    readFully(input, header)
                    val len = ByteBuffer.wrap(header).order(ByteOrder.BIG_ENDIAN).getInt().toInt() and 0x7FFFFFFF
                    if (len < 0 || len > 16 * 1024 * 1024) throw IOException("frame troppo grande: $len")
                    val payload = ByteArray(len)
                    readFully(input, payload)
                    mainHandler.post { callbacks.onFrame(payload) }
                }
            } catch (e: Exception) {
                if (running) mainHandler.post { callbacks.onError("lettura interrotta: ${e.message}") }
            }
        }
    }

    private fun writeLoop() {
        thread(name = "omh-tcp-write") {
            val output = outWriter
            if (output == null) return@thread
            try {
                while (running) {
                    val frame: ByteArray? = synchronized(outMonitor) {
                        while (outQueue.isEmpty() && running) outMonitor.wait()
                        outQueue.pollFirst()
                    }
                    if (frame != null) {
                        output.write(frame)
                        output.flush()
                    }
                }
            } catch (e: Exception) {
                if (running) mainHandler.post { callbacks.onError("scrittura interrotta: ${e.message}") }
            }
        }
    }

    private fun readFully(input: java.io.InputStream, buf: ByteArray) {
        var read = 0
        while (read < buf.size) {
            val n = input.read(buf, read, buf.size - read)
            if (n < 0) throw IOException("connessione chiusa dal peer")
            read += n
        }
    }
}
