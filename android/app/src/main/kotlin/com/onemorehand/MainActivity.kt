package com.onemorehand

import com.fabio278cpu.onemorehand.R
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.bluetooth.BluetoothDevice
import android.widget.Button
import android.widget.CompoundButton
import android.widget.Switch
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import com.google.android.material.textfield.TextInputEditText
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

class MainActivity : AppCompatActivity(), TcpClient.Callbacks {

    private lateinit var edAddress: TextInputEditText
    private lateinit var btnConnect: Button
    private lateinit var btnDisconnect: Button
    private lateinit var tvStatus: TextView
    private lateinit var tvSas: TextView
    private lateinit var btnConfirmPair: Button
    private lateinit var btnRejectPair: Button
    private lateinit var swEngine: Switch
    private lateinit var btnStopEngine: Button
    private lateinit var tvMetrics: TextView
    private lateinit var tvLog: TextView

    private var client: TcpClient? = null
    private val pairing = PairingEngine(Role.Initiator) // il telefono apre la connessione e invia il primo Hello
    private val llama = LlamaEngine()
    private var engineCtx: Long = 0
    private var engineRunning = false
    private val logLock = Any()
    private var metricsScheduled = false

    private val mainHandler = Handler(Looper.getMainLooper())

    // --- Wi-Fi scoperta (tappa 6) ---
    private var btnWifiDiscover: Button? = null
    private var tvWifiStatus: TextView? = null
    private var wifiDiscovery: WiFiDiscovery? = null

    // --- Bluetooth (tappa 6) ---
    private var btnBtScan: Button? = null
    private var btnBtEnable: Button? = null
    private var btnBtConnect: Button? = null
    private var tvBtStatus: TextView? = null
    private var tvBtDevices: TextView? = null
    private var bluetoothManager: BluetoothManager? = null
    private val discoveredDevices = mutableListOf<BluetoothDevice>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        edAddress = findViewById(R.id.edAddress)
        btnConnect = findViewById(R.id.btnConnect)
        btnDisconnect = findViewById(R.id.btnDisconnect)
        tvStatus = findViewById(R.id.tvStatus)
        tvSas = findViewById(R.id.tvSas)
        btnConfirmPair = findViewById(R.id.btnConfirmPair)
        btnRejectPair = findViewById(R.id.btnRejectPair)
        swEngine = findViewById(R.id.swEngine)
        btnStopEngine = findViewById(R.id.btnStopEngine)
        tvMetrics = findViewById(R.id.tvMetrics)
        tvLog = findViewById(R.id.tvLog)

        setViews(connected = false)

        // --- Wi-Fi scoperta (tappa 6) ---
        btnWifiDiscover = findViewById(R.id.btnWifiDiscover)
        tvWifiStatus = findViewById(R.id.tvWifiStatus)
        btnWifiDiscover?.setOnClickListener {
            if (wifiDiscovery == null) {
                wifiDiscovery = WiFiDiscovery(applicationContext) { ip, tcpPort, pcName ->
                    runOnUiThread {
                        tvWifiStatus?.text = getString(R.string.wifi_found, pcName, ip, tcpPort)
                        edAddress.setText("$ip:$tcpPort")
                        log("PC trovato in Wi-Fi: $pcName ($ip:$tcpPort)")
                    }
                }
            }
            if (!wifiDiscovery!!.start()) {
                tvWifiStatus?.text = getString(R.string.wifi_not_available)
            } else {
                tvWifiStatus?.text = getString(R.string.wifi_discovering)
                log("Ricerca PC in Wi-Fi avviata")
            }
        }

        // --- Bluetooth (tappa 6) ---
        btnBtScan = findViewById(R.id.btnBtScan)
        btnBtEnable = findViewById(R.id.btnBtEnable)
        btnBtConnect = findViewById(R.id.btnBtConnect)
        tvBtStatus = findViewById(R.id.tvBtStatus)
        tvBtDevices = findViewById(R.id.tvBtDevices)

        bluetoothManager = BluetoothManager(this, object : BluetoothManager.Callbacks {
            override fun onStateChanged(enabled: Boolean) {
                runOnUiThread {
                    tvBtStatus?.text = if (enabled) getString(R.string.bluetooth_connected)
                    else getString(R.string.bluetooth_disconnected)
                    btnBtScan?.isEnabled = enabled
                    btnBtConnect?.isEnabled = enabled && discoveredDevices.isNotEmpty()
                }
            }

            override fun onDeviceFound(device: BluetoothDevice) {
                runOnUiThread {
                    if (!discoveredDevices.any { it.address == device.address }) {
                        discoveredDevices.add(device)
                        tvBtDevices?.append("\n${device.name ?: "Sconosciuto"} (${device.address})")
                        btnBtConnect?.isEnabled = true
                    }
                }
            }

            override fun onDiscoveryFinished() {
                runOnUiThread {
                    tvBtStatus?.text = "Scansione completata: ${discoveredDevices.size} dispositivi"
                }
            }

            override fun onConnected() {
                runOnUiThread {
                    tvBtStatus?.text = getString(R.string.bluetooth_connected)
                    log("Bluetooth connesso")
                }
            }

            override fun onDisconnected() {
                runOnUiThread {
                    tvBtStatus?.text = getString(R.string.bluetooth_disconnected)
                    log("Bluetooth disconnesso")
                }
            }

            override fun onDataReceived(data: ByteArray) {
                runOnUiThread {
                    log("dati Bluetooth ricevuti: ${data.size} byte")
                }
            }

            override fun onError(msg: String) {
                runOnUiThread {
                    tvBtStatus?.text = getString(R.string.bluetooth_error, msg)
                    log("errore Bluetooth: $msg")
                }
            }
        })

        btnBtScan?.setOnClickListener {
            discoveredDevices.clear()
            tvBtDevices?.text = getString(R.string.bluetooth_devices)
            tvBtStatus?.text = getString(R.string.bluetooth_scanning)
            bluetoothManager?.startDiscovery()
        }

        btnBtEnable?.setOnClickListener {
            bluetoothManager?.requestEnable()
        }

        btnBtConnect?.setOnClickListener {
            val device = discoveredDevices.firstOrNull()
            if (device != null) {
                bluetoothManager?.connect(device)
            }
        }

        btnConnect.setOnClickListener {
            val addr = edAddress.text.toString().trim()
            if (addr.isEmpty()) { log("indirizzo PC mancante"); return@setOnClickListener }
            val parts = addr.split(":")
            if (parts.size != 2) { log("indirizzo invalido (usa host:porta)"); return@setOnClickListener }
            val host = parts[0]
            val port = parts[1].toIntOrNull()
            if (port == null) { log("porta invalida"); return@setOnClickListener }
            log("connessione a $addr ...")
            client = TcpClient(host, port, this)
            client!!.connect()
        }

        btnDisconnect.setOnClickListener {
            AppShallowLike.sendDisconnect(client)
            stopEngineLocked()
            client?.close()
            client = null
            setViews(connected = false)
            tvStatus.text = getString(R.string.status_disconnected)
            tvStatus.setTextColor(android.graphics.Color.parseColor("#d93025"))
            log(getString(R.string.msg_disconnected))
        }

        btnConfirmPair.setOnClickListener {
            pairing.userConfirmed()
            val confirm = pairing.confirmMessage()
            if (confirm != null) {
                client?.send(OmhCodec.encodeFrame(OmhCodec.encodePairConfirm(confirm)))
                log("SAS confermato: ${pairing.sasString}")
            }
            setPairingViews(visible = false)
        }

        btnRejectPair.setOnClickListener {
            client?.send(OmhCodec.encodeFrame(OmhCodec.encodePairResult(PairResult(false, "Abbinamento rifiutato dall'utente."))))
            pairing.state = PairingState.Failed
            setPairingViews(visible = false)
            log("pairing rifiutato")
        }

        swEngine.setOnCheckedChangeListener { _, isChecked ->
            if (isChecked) startEngine() else stopEngine()
        }

        btnStopEngine.setOnClickListener { stopEngine() }
    }

    /** Gestisce l'esito della richiesta di abilitazione Bluetooth. */
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: android.content.Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == BluetoothManager.REQUEST_ENABLE_BT) {
            val enabled = resultCode == android.app.Activity.RESULT_OK
            runOnUiThread {
                tvBtStatus?.text = if (enabled) getString(R.string.bluetooth_connected)
                else getString(R.string.bluetooth_disconnected)
                btnBtScan?.isEnabled = enabled
                btnBtConnect?.isEnabled = enabled && discoveredDevices.isNotEmpty()
            }
            if (enabled) log("Bluetooth abilitato") else log("Bluetooth non abilitato")
        }
    }

    private fun startEngine() {
        if (client == null) { log(getString(R.string.err_no_connection)); swEngine.isChecked = false; return }
        if (engineRunning) return
        if (!llama.isAvailable()) {
            log("motore nativo non disponibile: lib omh_llama viene fornita nello stadio 4 (NDK)")
            swEngine.isChecked = false
            return
        }
        engineCtx = llama.llamaInit("") // percorso modello GGUF da configurare nello stadio 4
        if (engineCtx == 0L) {
            log("inizializzazione motore fallita")
            swEngine.isChecked = false
            return
        }
        engineRunning = true
        swEngine.text = getString(R.string.engine_on)
        log("motore di calcolo attivo")
    }

    private fun stopEngine() {
        stopEngineLocked()
        swEngine.isChecked = false
        swEngine.text = getString(R.string.engine_off)
        log("motore fermo")
    }

    private fun stopEngineLocked() {
        if (engineCtx != 0L) {
            llama.llamaFree(engineCtx)
            engineCtx = 0L
        }
        engineRunning = false
    }

    // ---------------- TcpClient.Callbacks ----------------

    override fun onConnected() {
        tvStatus.text = getString(R.string.status_connected)
        tvStatus.setTextColor(android.graphics.Color.parseColor("#1b7f3a"))
        setViews(connected = true)
        log("connesso")
        // primo messaggio: Hello (chi inizia = telefono)
        val deviceId = "tel-${java.util.UUID.randomUUID()}"
        val hello = pairing.initiatorStart(
            deviceId.toByteArray(java.nio.charset.StandardCharsets.UTF_8),
            "Telefono",
            "Android ${android.os.Build.VERSION.RELEASE}",
        )
        client?.send(OmhCodec.encodeFrame(OmhCodec.encodeHello(hello)))
        startMetricsLoop()
        startPingLoop()
    }

    override fun onDisconnected() {
        mainHandler.post {
            setViews(connected = false)
            tvStatus.text = getString(R.string.status_disconnected)
            tvStatus.setTextColor(android.graphics.Color.parseColor("#d93025"))
            log("disconnesso")
        }
    }

    override fun onFrame(payload: ByteArray) {
        mainHandler.post { dispatchFrameUi(payload) }
    }

    override fun onError(msg: String) {
        mainHandler.post { log("errore: $msg") }
    }

    // ---------------- protocollo ----------------

    private fun dispatchFrameUi(payload: ByteArray) {
        // PairResult è l'ultimo messaggio del pairing: viaggia sempre in chiaro
        // (tag campo 1 = 0x08), indipendentemente dallo stato in cui ci troviamo.
        if (payload.firstOrNull()?.toInt() == 0x08) {
            try {
                val result = OmhCodec.decodePairResult(payload)
                if (result.ok) {
                    pairing.state = PairingState.Established
                    log("pairing confermato dal PC")
                } else {
                    pairing.state = PairingState.Failed
                    log("pairing rifiutato: ${result.reason}")
                    setPairingViews(visible = false)
                    tvStatus.text = getString(R.string.msg_pairing_fail)
                    tvStatus.setTextColor(android.graphics.Color.parseColor("#d93025"))
                }
                return
            } catch (_: Exception) {}
        }

        when {
            pairing.state == PairingState.KeysExchanged && pairing.state != PairingState.SasDisplayed -> {
                // primo messaggio atteso: HelloAck
                try {
                    val ack = OmhCodec.decodeHelloAck(payload)
                    val req = pairing.handleHelloAck(ack)
                    client?.send(OmhCodec.encodeFrame(OmhCodec.encodePairRequest(req)))
                    log("PairRequest inviato, SAS: ${pairing.sasString}")
                    tvSas.text = pairing.sasString
                    setPairingViews(visible = true)
                } catch (e: Exception) { log("pairing HelloAck: ${e.message}") }
            }
            pairing.state == PairingState.SasDisplayed -> {
                try {
                    val resp = OmhCodec.decodePairResponse(payload)
                    pairing.handlePairResponse(resp)
                    tvSas.text = pairing.sasString
                    log("PairResponse ricevuto. Confronta il SAS e premi Conferma.")
                } catch (e: Exception) { log("pairing PairResponse: ${e.message}") }
            }
            pairing.state == PairingState.Confirmed -> {
                try {
                    val confirm = OmhCodec.decodePairConfirm(payload)
                    val ok = pairing.handlePairConfirm(confirm)
                    setPairingViews(visible = false)
                    if (ok) {
                        pairing.state = PairingState.Established
                        val (shared, fixed) = pairing.sessionKeys()!!
                        val key = OmhCrypto.deriveSessionKey(
                            shared,
                            pairing.publicKey,
                            pairing.theirPublicKey?.encoded ?: ByteArray(0),
                        )
                        ChannelStore.channel = Channel(key, fixed)
                        // il PC si aspetta il nostro PairResult (in chiaro, ultimo messaggio del pairing)
                        client?.send(OmhCodec.encodeFrame(OmhCodec.encodePairResult(pairing.result(true))))
                        tvStatus.text = getString(R.string.msg_pairing_ok)
                        tvStatus.setTextColor(android.graphics.Color.parseColor("#1b7f3a"))
                        log(getString(R.string.msg_pairing_ok))
                    } else {
                        client?.send(OmhCodec.encodeFrame(OmhCodec.encodePairResult(pairing.result(false))))
                        tvStatus.text = getString(R.string.msg_pairing_fail)
                        tvStatus.setTextColor(android.graphics.Color.parseColor("#d93025"))
                        log(getString(R.string.msg_pairing_fail))
                    }
                } catch (e: Exception) { log("pairing PairConfirm: ${e.message}") }
            }
            pairing.state == PairingState.Established -> {
                try {
                    val channel = ChannelStore.channel
                        ?: throw IllegalStateException("canale cifrato mancante")
                    val plain = OmhCrypto.aesGcmDecrypt(
                        channel.key,
                        channel.rxSeq.get(),
                        channel.fixedNonce,
                        payload,
                    )
                    channel.rxSeq.incrementAndGet()
                    dispatchPlain(plain)
                } catch (e: Exception) {
                    log("decodifica frame cifrato: ${e.message}")
                }
            }
            else -> {}
        }
    }

    private fun dispatchPlain(plain: ByteArray) {
        // tenta i messaggi attesi dopo il pairing (in chiaro o subito dopo il pairing)
        try {
            val result = OmhCodec.decodePairResult(plain)
            if (result.ok) {
                pairing.state = PairingState.Established
                log("pairing confermato dal PC")
            } else {
                log("pairing rifiutato: ${result.reason}")
            }
            return
        } catch (_: Exception) {}
        try {
            val resp = OmhCodec.decodeComputeResponse(plain)
            val text = String(resp.result, java.nio.charset.StandardCharsets.UTF_8)
            log("risposta AI (${resp.engine}): $text")
            return
        } catch (_: Exception) {}
        try {
            val req = OmhCodec.decodeComputeRequest(plain)
            val text = String(req.prompt, java.nio.charset.StandardCharsets.UTF_8)
            val channel = ChannelStore.channel
                ?: throw IllegalStateException("canale cifrato mancante")
            val response = if (llama.isAvailable() && engineCtx != 0L && engineRunning) {
                val nPredict = req.params.get("n_predict")?.toIntOrNull() ?: 128
                val temperature = req.params.get("temperature")?.toFloatOrNull() ?: 0.7f
                val generated = llama.llamaGenerate(engineCtx, text, nPredict, temperature)
                ComputeResponse(
                    req.taskType,
                    generated.toByteArray(java.nio.charset.StandardCharsets.UTF_8),
                    -1,
                    0.0,
                    "Telefono (JNI)",
                )
            } else {
                ComputeResponse(
                    req.taskType,
                    "errore: motore nativo non disponibile".toByteArray(java.nio.charset.StandardCharsets.UTF_8),
                    -1,
                    0.0,
                    "errore",
                )
            }
            val encrypted = OmhCrypto.aesGcmEncrypt(
                channel.key,
                channel.txSeq.getAndIncrement(),
                channel.fixedNonce,
                OmhCodec.encodeComputeResponse(response),
            )
            client?.send(OmhCodec.encodeFrame(encrypted))
            log("ComputeResponse inviato al PC (${response.engine})")
            return
        } catch (_: Exception) {}
        try {
            val m = OmhCodec.decodeMetrics(plain)
            tvMetrics.text = buildString {
                append("RAM ${m.ramUsedMb}/${m.ramTotalMb} MB\n")
                append("CPU ${m.cpuPercent.toInt()}%\n")
                append("Batteria ${m.batteryLevelPercent}% ${if (m.batteryCharging) "in carica" else "scarica"}\n")
                append("Temp ${m.temperatureC}°C\n")
                append("Collegamento ${m.connMbps.toString("0.0")} MB/s\n")
                append("${m.deviceId} / ${m.os}")
            }
            log("metriche ricevute")
            return
        } catch (_: Exception) {}
        try {
            OmhCodec.decodePong(plain) // keep-alive
            return
        } catch (_: Exception) {}
    }

    private fun startMetricsLoop() {
        if (metricsScheduled) return
        metricsScheduled = true
        thread(name = "omh-metrics") {
            while (client != null) {
                try {
                    Thread.sleep(2000)
                    val m = MetricsReader.read(applicationContext)
                    val channel = ChannelStore.channel
                    val payload = if (channel != null) {
                        // txSeq atomico: nonce AES-GCM mai riutilizzato anche con
                        // metriche (2s) e ping (3s) inviati da thread distinti.
                        val seq = channel.txSeq.getAndIncrement()
                        val encrypted = OmhCrypto.aesGcmEncrypt(
                            channel.key,
                            seq,
                            channel.fixedNonce,
                            OmhCodec.encodeMetrics(m),
                        )
                        OmhCodec.encodeFrame(encrypted)
                    } else {
                        OmhCodec.encodeFrame(OmhCodec.encodeMetrics(m))
                    }
                    client?.send(payload)
                } catch (e: Exception) {
                    mainHandler.post { log("metriche: ${e.message}") }
                }
            }
            metricsScheduled = false
        }
    }

    private fun startPingLoop() {
        thread(name = "omh-ping") {
            while (client != null) {
                try {
                    Thread.sleep(3000)
                    val ts = System.currentTimeMillis()
                    val ping = OmhCodec.encodePing(Ping(ts))
                    val frame = ChannelStore.channel?.let { c ->
                        val seq = c.txSeq.getAndIncrement()
                        val enc = OmhCrypto.aesGcmEncrypt(c.key, seq, c.fixedNonce, ping)
                        OmhCodec.encodeFrame(enc)
                    } ?: OmhCodec.encodeFrame(ping)
                    client?.send(frame)
                } catch (e: Exception) {
                    mainHandler.post { log("ping: ${e.message}") }
                    break
                }
            }
        }
    }

    private fun log(msg: String) {
        mainHandler.post {
            val line = "${java.text.SimpleDateFormat("HH:mm:ss", java.util.Locale.getDefault()).format(java.util.Date())} $msg"
            tvLog.append("$line\n")
        }
    }

    private fun setViews(connected: Boolean) {
        btnConnect.isEnabled = !connected
        btnDisconnect.isEnabled = connected
        swEngine.isEnabled = connected
        btnStopEngine.isEnabled = connected && engineRunning
    }

    private fun setPairingViews(visible: Boolean) {
        val v = if (visible) android.view.View.VISIBLE else android.view.View.GONE
        tvSas.visibility = v
        btnConfirmPair.visibility = v
        btnRejectPair.visibility = v
    }
}

/** Stato del canale cifrato condiviso tra i thread (semplificazione v1). */
object ChannelStore {
    var channel: Channel? = null
}

class Channel(
    val key: ByteArray,
    val fixedNonce: ByteArray,
    val txSeq: AtomicInteger = AtomicInteger(0),
    val rxSeq: AtomicInteger = AtomicInteger(0),
)

/** Invio di messaggi "grezzi" dal client (semplificazione v1). */
object AppShallowLike {
    fun sendDisconnect(client: TcpClient?) {
        client?.send(OmhCodec.encodeFrame(OmhCodec.encodeDisconnect()))
    }
}
