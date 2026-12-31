package com.onemorehand

import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.display.DisplayManager
import android.net.TrafficStats
import android.os.Build
import android.os.SystemClock
import android.os.BatteryManager
import java.io.BufferedReader
import java.io.FileReader
import java.util.concurrent.TimeUnit

/**
 * Misure di risorse del telefono, lette da /proc e BatteryManager.
 * Denominatore comune con `core/src/metrics.rs` (DeviceMetrics).
 */
data class DeviceMetrics(
    val deviceId: String,
    val os: String,
    val ramTotalMb: Long,
    val ramUsedMb: Long,
    val cpuPercent: Double,
    val batteryLevelPercent: Int,
    val batteryCharging: Boolean,
    val temperatureC: Int,
    val connMbps: Double,
)

object MetricsReader {
    private var lastCpuTotal = -1L
    private var lastCpuIdle = -1L
    private var lastNetTime: Long = -1
    private var lastNetBytes = -1L

    private const val CPU_SAMPLE_MS: Long = 150

    @SuppressLint("HardwareIds")
    fun read(context: Context): DeviceMetrics {
        val mem = readMemory()
        val cpu = readCpuPercent()
        val batt = readBattery(context)
        val batteryLevelPercent = batt.first
        val (batteryCharging, temperatureC) = batt.second
        val net = readNetMbps()
        val deviceId = readDeviceId(context)
        val os = "${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})"
        return DeviceMetrics(
            deviceId = deviceId,
            os = os,
            ramTotalMb = mem.total,
            ramUsedMb = mem.used,
            cpuPercent = cpu,
            batteryLevelPercent = batteryLevelPercent,
            batteryCharging = batteryCharging,
            temperatureC = temperatureC,
            connMbps = net,
        )
    }

    private data class Memory(val total: Long, val used: Long)

    private fun readMemory(): Memory {
        var total = 0L; var available = 0L
        BufferedReader(FileReader("/proc/meminfo")).use { reader ->
            var line = reader.readLine()
            while (line != null) {
                when {
                    line.startsWith("MemTotal:") -> total = parseKb(line)
                    line.startsWith("MemAvailable:") -> available = parseKb(line)
                }
                line = reader.readLine()
            }
        }
        return Memory(total, total - available.coerceAtMost(total))
    }

    private fun parseKb(line: String): Long {
        val parts = line.trim().split(Regex("\\s+"))
        return if (parts.size >= 2) parts[1].toLongOrNull() ?: 0L else 0L
    }

    /**
     * Percentuale di CPU da /proc/stat (prima riga `cpu ...`), due campioni.
     */
    private fun readCpuPercent(): Double {
        val first = readCpuCounters()
        if (first == null) return -1.0
        Thread.sleep(CPU_SAMPLE_MS)
        val second = readCpuCounters() ?: return -1.0
        val totalDelta = (second.first - first.first).coerceAtLeast(0)
        val idleDelta = (second.second - first.second).coerceAtLeast(0)
        return if (totalDelta > 0) (1.0 - idleDelta.toDouble() / totalDelta) * 100.0 else 0.0
    }

    /** (totale tick, tick di idle) da /proc/stat. */
    private fun readCpuCounters(): Pair<Long, Long>? {
        return BufferedReader(FileReader("/proc/stat")).use { reader ->
            val line = reader.readLine() ?: return null
            val parts = line.trim().split(Regex("\\s+")).drop(1).map { it.toLongOrNull() ?: 0L }
            if (parts.size < 4) return null
            val user = parts[0]; val nice = parts[1]; val system = parts[2]; val idle = parts[3]
            val iowait = if (parts.size > 4) parts[4] else 0L
            val irq = if (parts.size > 5) parts[5] else 0L
            val softirq = if (parts.size > 6) parts[6] else 0L
            val steal = if (parts.size > 7) parts[7] else 0L
            val total = user + nice + system + idle + iowait + irq + softirq + steal
            return Pair(total, idle)
        }
    }

    @SuppressLint("MissingPermission")
    private fun readBattery(context: Context): Pair<Int, Pair<Boolean, Int>> {
        // (livello, (carica, temperatura decimi °C))
        val intent = context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
        val level = intent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = intent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val plugged = intent?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0
        val tempDeci = intent?.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0) ?: 0
        val levelPct = if (level >= 0 && scale > 0) (level * 100 / scale) else -1
        val charging = plugged != 0
        val tempC = (tempDeci / 10).coerceAtLeast(0)
        return Pair(levelPct, Pair(charging, tempC))
    }

    /** Velocità di collegamento stimata in MB/s dal traffico totale del dispositivo. */
    private fun readNetMbps(): Double {
        val now = SystemClock.elapsedRealtime()
        val bytes = TrafficStats.getTotalRxBytes() + TrafficStats.getTotalTxBytes()
        if (lastNetTime < 0) {
            lastNetTime = now
            lastNetBytes = bytes
            return 0.0
        }
        val elapsedMs = now - lastNetTime
        lastNetTime = now
        val delta = (bytes - lastNetBytes).coerceAtLeast(0)
        lastNetBytes = bytes
        if (elapsedMs <= 0) return 0.0
        return (delta.toDouble() / elapsedMs) * 1000.0 / 1_000_000.0 // MB/s
    }

    @SuppressLint("HardwareIds")
    private fun readDeviceId(context: Context): String {
        return try {
            val aid = android.provider.Settings.Secure.getString(
                context.contentResolver, android.provider.Settings.Secure.ANDROID_ID)
            if (aid != null && aid.isNotEmpty()) "tel-$aid" else "tel-${java.util.UUID.randomUUID()}"
        } catch (_: Exception) {
            "tel-${java.util.UUID.randomUUID()}"
        }
    }
}
