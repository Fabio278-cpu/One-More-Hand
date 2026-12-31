//! Misurazioni di risorse: RAM, CPU, batteria, temperatura e velocita del collegamento.
//!
//! `DeviceMetrics` e' il denominatore comune: sul PC viene raccolto con `sysinfo`,
//! sul telefono viene costruito in Kotlin da `/proc` e `BatteryManager` e inviato
//! al PC dentro il messaggio protobuf `Metrics`.

use crate::protocol::Metrics as ProtoMetrics;
use crate::Result;
use std::time::{Duration, Instant};
use sysinfo::{Networks, System};

/// Misure di un dispositivo, indipendenti dalla piattaforma.
#[derive(Clone, Debug, Default)]
pub struct DeviceMetrics {
    pub device_id: String,
    pub os: String,
    pub ram_total_mb: i64,
    pub ram_used_mb: i64,
    pub cpu_percent: f64,
    pub battery_level_percent: Option<u8>,
    pub battery_charging: Option<bool>,
    pub temperature_c: Option<i32>,
    /// Velocita del collegamento in megabyte al secondo (stima su intervallo di misura).
    pub conn_mbps: f64,
}

impl DeviceMetrics {
    pub fn to_proto(&self) -> ProtoMetrics {
        ProtoMetrics {
            ram_total_mb: self.ram_total_mb,
            ram_used_mb: self.ram_used_mb,
            cpu_percent: self.cpu_percent,
            battery_level: self.battery_level_percent.unwrap_or(0) as i32,
            battery_charging: self.battery_charging.unwrap_or(false),
            temperature_c: self.temperature_c.unwrap_or(0),
            conn_mbps: self.conn_mbps,
            device_id: self.device_id.clone(),
            os: self.os.clone(),
        }
    }

    pub fn from_proto(m: &ProtoMetrics) -> Self {
        Self {
            device_id: m.device_id.clone(),
            os: m.os.clone(),
            ram_total_mb: m.ram_total_mb,
            ram_used_mb: m.ram_used_mb,
            cpu_percent: m.cpu_percent,
            battery_level_percent: Some(m.battery_level as u8),
            battery_charging: Some(m.battery_charging),
            temperature_c: Some(m.temperature_c),
            conn_mbps: m.conn_mbps,
        }
    }
}

/// Raccoglie le misure sul PC (host Windows/Linux).
pub struct PcMetricsCollector {
    device_id: String,
    os: String,
    sys: System,
    net: Networks,
    prev_net: Option<(u64, Instant)>,
}

impl PcMetricsCollector {
    pub fn new() -> Result<Self> {
        let sys = System::new_all();
        let net = Networks::new();
        Ok(Self {
            device_id: format!("pc-{}", rand::random::<u64>()),
            os: sysinfo::System::os_version().unwrap_or_else(|| "Unknown".to_string()),
            sys,
            net,
            prev_net: None,
        })
    }
}

impl MetricsCollector for PcMetricsCollector {
    fn collect(&mut self) -> DeviceMetrics {
        self.sys.refresh_all();
        // La percentuale di CPU richiede due campioni ravvicinati.
        std::thread::sleep(Duration::from_millis(120));
        self.sys.refresh_all();

        let cpu_percent = self.sys.global_cpu_usage() as f64;
        let ram_total_mb = (self.sys.total_memory() / 1024 / 1024) as i64;
        let ram_used_mb = (self.sys.used_memory() / 1024 / 1024) as i64;

        // Batteria e temperatura non sono esposte da sysinfo 0.33 su Windows;
        // sul telefono vengono fornite dal lato Kotlin.
        let battery_level_percent: Option<u8> = None;
        let battery_charging: Option<bool> = None;
        let temperature_c: Option<i32> = None;

        self.net.refresh(false);
        let now = Instant::now();
        let net_bytes: u64 = self
            .net
            .iter()
            .map(|(_, n)| n.received() + n.transmitted())
            .sum();
        let conn_mbps = match self.prev_net {
            Some((prev, prev_time)) => {
                let elapsed = now.duration_since(prev_time).as_secs_f64();
                if elapsed > 0.0 {
                    (net_bytes - prev) as f64 / elapsed / 1_000_000.0
                } else {
                    0.0
                }
            }
            None => 0.0,
        };
        self.prev_net = Some((net_bytes, now));

        DeviceMetrics {
            device_id: self.device_id.clone(),
            os: self.os.clone(),
            ram_total_mb,
            ram_used_mb,
            cpu_percent,
            battery_level_percent,
            battery_charging,
            temperature_c,
            conn_mbps,
        }
    }
}

/// Wrapper per le misure già rilevate sul telefono (inviate dal lato Kotlin).
#[derive(Clone, Debug)]
pub struct PhoneMetricsCollector {
    pub metrics: DeviceMetrics,
}

impl MetricsCollector for PhoneMetricsCollector {
    fn collect(&mut self) -> DeviceMetrics {
        self.metrics.clone()
    }
}

/// Raccoglie le misure di un dispositivo (PC o telefono).
pub trait MetricsCollector: Send + Sync {
    fn collect(&mut self) -> DeviceMetrics;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_metrics_passthrough() {
        let mut c = PhoneMetricsCollector {
            metrics: DeviceMetrics {
                device_id: "tel-1".into(),
                os: "Android 14".into(),
                ram_total_mb: 6144,
                ram_used_mb: 2048,
                cpu_percent: 15.0,
                battery_level_percent: Some(55),
                battery_charging: Some(false),
                temperature_c: Some(36),
                conn_mbps: 12.5,
            },
        };
        let m = c.collect();
        assert_eq!(m.ram_total_mb, 6144);
        assert_eq!(m.temperature_c, Some(36));
        assert_eq!(m.conn_mbps, 12.5);
        let proto = m.to_proto();
        let back = DeviceMetrics::from_proto(&proto);
        assert_eq!(back.battery_level_percent, Some(55));
    }

    #[test]
    fn pc_collector_returns_sane_values() {
        let mut c = PcMetricsCollector::new().expect("sysinfo deve inizializzarsi");
        let m = c.collect();
        assert!(
            m.ram_total_mb > 0,
            "la RAM totale deve essere maggiore di zero"
        );
        assert!(
            !m.os.is_empty(),
            "il nome del sistema operativo deve essere presente"
        );
    }
}
