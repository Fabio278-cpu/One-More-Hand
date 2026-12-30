package com.onemorehand

import android.content.Context
import android.net.wifi.WifiManager
import java.io.IOException
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import kotlin.concurrent.thread

/**
 * Scoperta PC in rete Wi-Fi locale tramite beacon UDP.
 *
 * Il PC trasmette periodicamente un datagramma della forma:
 *   OMH-BEACON|<device_id>|<pc_name>|<tcp_port>
 * Su UDP broadcast alla porta [BEACON_PORT] (8765).
 *
 * Questa classe ascolta su quella porta e, quando riceve un beacon valido,
 * invoca [onPcDiscovered] con indirizzo IP, porta TCP e nome del PC.
 *
 * Richiede il permesso `CHANGE_WIFI_MULTICAST_STATE` (per il MulticastLock)
 * e `ACCESS_WIFI_STATE` (già presente nel manifest).
 */
class WiFiDiscovery private constructor(
    private val context: Context,
    private val callback: (ip: String, tcpPort: Int, pcName: String) -> Unit,
) {
    companion object {
        /** Porta UDP su cui il PC trasmette i beacon (deve coincidere con pc/src/discovery.rs). */
        const val BEACON_PORT: Int = 8765
    }

    private val wifiManager = context.getSystemService(Context.WIFI_SERVICE) as WifiManager
    private var multicastLock: WifiManager.MulticastLock? = null
    private var socket: DatagramSocket? = null
    private var running = false

    /** Avvia l'ascolto dei beacon Wi-Fi. */
    fun start(): Boolean {
        if (running) return true
        running = true

        // Acquisisce il multicast lock così il dispositivo riceve i pacchetti broadcast/multicast.
        multicastLock = wifiManager.createMulticastLock("omh-wifi-discovery")
        multicastLock?.setReferenceCounted(true)
        multicastLock?.acquire()

        thread(name = "omh-wifi-discovery") {
            try {
                socket = DatagramSocket(BEACON_PORT)
                socket?.broadcast = true
                val buffer = ByteArray(1024)
                val packet = DatagramPacket(buffer, buffer.size)
                while (running) {
                    socket?.receive(packet)
                    val data = String(buffer.copyOfRange(0, packet.length))
                    val ip = packet.address.hostAddress
                    parseBeacon(data)?.let { (pcName, tcpPort) ->
                        // Notifica sul thread principale (il chiamante si occupa dell'UI).
                        android.os.Handler(android.os.Looper.getMainLooper()).post {
                            callback(ip, tcpPort, pcName)
                        }
                    }
                }
            } catch (e: IOException) {
                if (running) {
                    android.os.Handler(android.os.Looper.getMainLooper()).post {
                        // Il chiamante decide come mostrare l'errore.
                    }
                }
            } finally {
                stop()
            }
        }
        return true
    }

    /** Ferma l'ascolto dei beacon. */
    fun stop() {
        running = false
        try { socket?.close() } catch (_: Exception) {}
        socket = null
        multicastLock?.release()
        multicastLock = null
    }

    private fun parseBeacon(data: String): Pair<String, Int>? {
        val parts = data.split('|')
        if (parts.size != 4 || parts[0] != "OMH-BEACON") return null
        val pcName = parts[1]
        val tcpPort = parts[3].toIntOrNull() ?: return null
        return Pair(pcName, tcpPort)
    }
}
