package com.onemorehand

import android.app.Activity
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothSocket
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.util.UUID
import kotlin.concurrent.thread

/**
 * Gestione Bluetooth del telefono: scansione dispositivi, elenco accoppiati,
 * connessione RFCOMM (Serial Port Profile) per invio comandi e ricezione stato.
 *
 * Il Bluetooth è un canale leggero "comandi e stato" (tappa 6): il pairing
 * cifrato AES-256-GCM rimane sul trasporto TCP; qui si gestisce solo la
 * scoperta e il trasporto RFCOMM di base.
 *
 * Richiede i permessi (targetSdk 34):
 *   BLUETOOTH_CONNECT, BLUETOOTH_SCAN (runtime, da richiedere all'utente)
 *   BLUETOOTH, BLUETOOTH_ADMIN (manifest, legacy)
 */
class BluetoothManager(private val activity: Activity) {

    /** UUID SPP (Serial Port Profile) standard per RFCOMM. */
    companion object {
        const val SPP_UUID_STRING = "00001101-0000-1000-8000-00805F9B34FB"
        val SPP_UUID: UUID = UUID.fromString(SPP_UUID_STRING)
    }

    interface Callbacks {
        fun onStateChanged(enabled: Boolean)
        fun onDeviceFound(device: BluetoothDevice)
        fun onDiscoveryFinished()
        fun onConnected()
        fun onDisconnected()
        fun onDataReceived(data: ByteArray)
        fun onError(msg: String)
    }

    private val adapter: BluetoothAdapter? = BluetoothAdapter.getDefaultAdapter()
    private val callbacks: Callbacks
    private var socket: BluetoothSocket? = null
    private var inputStream: InputStream? = null
    private var outputStream: OutputStream? = null
    private var running = false
    private var discoverThread: Thread? = null

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            val action = intent?.action ?: return
            when (action) {
                BluetoothDevice.ACTION_FOUND -> {
                    intent.getParcelableExtra<BluetoothDevice>(BluetoothDevice.EXTRA_DEVICE)?.let { device ->
                        callbacks.onDeviceFound(device)
                    }
                }
                BluetoothAdapter.ACTION_DISCOVERY_FINISHED -> {
                    running = false
                    callbacks.onDiscoveryFinished()
                }
            }
        }
    }

    constructor(activity: Activity, callbacks: Callbacks) : this(activity) {
        this.callbacks = callbacks
        val filter = IntentFilter()
        filter.addAction(BluetoothDevice.ACTION_FOUND)
        filter.addAction(BluetoothAdapter.ACTION_DISCOVERY_FINISHED)
        activity.registerReceiver(receiver, filter)
    }

    /** Se il Bluetooth è disponibile su questo dispositivo. */
    fun isAvailable(): Boolean = adapter != null

    /** Se il Bluetooth è attualmente abilitato. */
    fun isEnabled(): Boolean = adapter?.isEnabled ?: false

    /** Richiede all'utente di abilitare Bluetooth (risultato in onActivityResult). */
    fun requestEnable(): Boolean {
        if (!isAvailable()) {
            callbacks.onError("Bluetooth non disponibile su questo dispositivo")
            return false
        }
        if (isEnabled()) {
            callbacks.onStateChanged(true)
            return true
        }
        val intent = Intent(BluetoothAdapter.ACTION_REQUEST_ENABLE)
        activity.startActivityForResult(intent, REQUEST_ENABLE_BT)
        return true
    }

    /** Restituisce i dispositivi già accoppiati (bonded). */
    fun bondedDevices(): List<BluetoothDevice> {
        return adapter?.bondedDevices?.toList() ?: emptyList()
    }

    /** Avvia la scoperta di dispositivi Bluetooth nelle vicinanze. */
    fun startDiscovery() {
        if (!isAvailable()) {
            callbacks.onError("Bluetooth non disponibile")
            return
        }
        if (!isEnabled()) {
            callbacks.onError("Bluetooth non abilitato")
            return
        }
        running = true
        adapter?.startDiscovery()
    }

    /** Ferma la scoperta. */
    fun stopDiscovery() {
        adapter?.cancelDiscovery()
        running = false
    }

    /** Si connette a un dispositivo via RFCOMM (SPP). */
    fun connect(device: BluetoothDevice) {
        if (!isAvailable()) {
            callbacks.onError("Bluetooth non disponibile")
            return
        }
        disconnect()
        thread(name = "omh-bt-connect") {
            try {
                socket = device.createRfcommSocketToServiceRecord(SPP_UUID)
                // Annulla eventuali scoperte in corso prima di connettersi.
                adapter?.cancelDiscovery()
                socket?.connect()
                inputStream = socket?.inputStream
                outputStream = socket?.outputStream
                running = true
                activity.runOnUiThread { callbacks.onConnected() }
                readLoop()
            } catch (e: IOException) {
                running = false
                try { socket?.close() } catch (_: Exception) {}
                socket = null
                activity.runOnUiThread { callbacks.onError("connessione Bluetooth fallita: ${e.message}") }
            }
        }
    }

    /** Invia dati sul canale RFCOMM. */
    fun send(data: ByteArray): Boolean {
        if (!running || outputStream == null) return false
        return try {
            outputStream?.write(data)
            outputStream?.flush()
            true
        } catch (e: IOException) {
            running = false
            activity.runOnUiThread { callbacks.onError("invio Bluetooth fallito: ${e.message}") }
            disconnect()
            false
        }
    }

    /** Chiude la connessione Bluetooth. */
    fun disconnect() {
        running = false
        try { inputStream?.close() } catch (_: Exception) {}
        try { outputStream?.close() } catch (_: Exception) {}
        try { socket?.close() } catch (_: Exception) {}
        inputStream = null
        outputStream = null
        socket = null
        activity.runOnUiThread { callbacks.onDisconnected() }
    }

    private fun readLoop() {
        thread(name = "omh-bt-read") {
            val buffer = ByteArray(1024)
            while (running) {
                try {
                    val len = inputStream?.read(buffer) ?: break
                    if (len > 0) {
                        val data = buffer.copyOfRange(0, len)
                        activity.runOnUiThread { callbacks.onDataReceived(data) }
                    }
                } catch (e: IOException) {
                    if (running) {
                        running = false
                        activity.runOnUiThread { callbacks.onError("lettura Bluetooth interrotta: ${e.message}") }
                    }
                    break
                }
            }
            disconnect()
        }
    }

    companion object {
        private const val REQUEST_ENABLE_BT = 1001
    }
}
