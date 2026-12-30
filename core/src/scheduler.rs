//! Scheduler di esecuzione: sceglie la modalità più veloce tra PC e telefono,
//! adattandosi a temperatura, batteria e RAM del telefono.
//!
//! Modalità:
//! - `PcOnly`       – tutto gira sul PC (llama.cpp locale).
//! - `PhoneOnly`    – tutto gira sul telefono (RPC cifrato).
//! - `SharedRpc`    – modello condiviso: il telefono esegue l'inferenza, il PC
//!   invia prompt e riceve risposte dentro il canale cifrato.
//! - `SplitTasks`   – compiti separati: il telefono prende i carichi che gestisce
//!   (chat, riassunto), il PC il resto (calcolo, coding pesante).

use crate::metrics::DeviceMetrics;

/// Modalità di esecuzione supportata.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    PcOnly,
    PhoneOnly,
    SharedRpc,
    SplitTasks,
}

impl Mode {
    pub fn label_it(&self) -> &'static str {
        match self {
            Mode::PcOnly => "Solo PC",
            Mode::PhoneOnly => "Tutto sul telefono",
            Mode::SharedRpc => "Modello condiviso (RPC cifrato)",
            Mode::SplitTasks => "Compiti separati",
        }
    }

    pub fn label_en(&self) -> &'static str {
        match self {
            Mode::PcOnly => "PC only",
            Mode::PhoneOnly => "All on phone",
            Mode::SharedRpc => "Shared model (encrypted RPC)",
            Mode::SplitTasks => "Split tasks",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Mode::PcOnly => "PcOnly",
            Mode::PhoneOnly => "PhoneOnly",
            Mode::SharedRpc => "SharedRpc",
            Mode::SplitTasks => "SplitTasks",
        }
    }
}

impl std::str::FromStr for Mode {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "PcOnly" => Ok(Mode::PcOnly),
            "PhoneOnly" => Ok(Mode::PhoneOnly),
            "SharedRpc" => Ok(Mode::SharedRpc),
            "SplitTasks" => Ok(Mode::SplitTasks),
            _ => Err(()),
        }
    }
}

/// Misure del telefono rilevate dal motore di calcolo.
#[derive(Clone, Debug, Default)]
pub struct PhoneReport {
    pub connected: bool,
    pub tok_per_sec: f64,
    pub latency_ms: u64,
    pub ram_free_mb: i64,
    pub temperature_c: Option<i32>,
    pub battery_percent: Option<u8>,
    pub battery_charging: bool,
}

/// Misure del PC.
#[derive(Clone, Debug, Default)]
pub struct PcReport {
    pub tok_per_sec_estimate: f64,
    pub ram_free_mb: i64,
}

/// Soglie oltre cui il telefono viene scaricato (throttling termico/batteria).
const THROTTLE_TEMP_C: i32 = 45;
const MIN_BATTERY_PERCENT_WHEN_DISCHARGING: u8 = 20;
/// RAM libera minima affinché il telefono possa ospitare un modello.
const MIN_RAM_FREE_MB: i64 = 512;

/// Task AI che vanno meglio sul PC (calcolo e coding pesante).
const TASK_PC_ONLY: &[&str] = &["calc", "code"];

/// Scheduler delle modalità.
pub struct ModeScheduler {
    pub preferred: Mode,
}

impl ModeScheduler {
    pub fn new(preferred: Mode) -> Self {
        Self { preferred }
    }

    /// Restituisce `true` se il telefono è in stato di stress e deve essere scaricato.
    pub fn throttled(report: &PhoneReport) -> bool {
        if report.temperature_c.is_some_and(|t| t >= THROTTLE_TEMP_C) {
            return true;
        }
        if !report.battery_charging {
            if let Some(pct) = report.battery_percent {
                if pct <= MIN_BATTERY_PERCENT_WHEN_DISCHARGING {
                    return true;
                }
            }
        }
        false
    }

    /// Il telefono è utilizzabile come motore di calcolo in questo momento.
    pub fn phone_usable(report: &PhoneReport) -> bool {
        report.connected && report.ram_free_mb >= MIN_RAM_FREE_MB && !Self::throttled(report)
    }

    /// Seleziona la modalità effettiva a partire da quella preferita e dalle misure attuali.
    /// Quando il telefono non è utilizzabile, si cade sempre su `PcOnly` (il PC prosegue da solo).
    pub fn select(&self, phone: Option<&PhoneReport>, _pc: &PcReport) -> Mode {
        let phone_usable = phone.is_some_and(Self::phone_usable);
        match self.preferred {
            Mode::PcOnly => Mode::PcOnly,
            Mode::PhoneOnly => {
                if phone_usable {
                    Mode::PhoneOnly
                } else {
                    Mode::PcOnly
                }
            }
            Mode::SharedRpc => {
                if phone_usable {
                    Mode::SharedRpc
                } else {
                    Mode::PcOnly
                }
            }
            Mode::SplitTasks => {
                if phone_usable {
                    Mode::SplitTasks
                } else {
                    Mode::PcOnly
                }
            }
        }
    }

    /// Route un singolo task: decide la modalità effettiva (dopo fallback su `PcOnly`)
    /// e il motore di calcolo da usare per quel task.
    ///
    /// I task `calc` e `code` vanno sempre sul PC; chat, riassunto, traduzione,
    /// riscrittura (e task sconosciuti) vanno sul telefono se usabile, altrimenti su PC.
    pub fn route_task(
        &self,
        task_type: &str,
        phone: Option<&PhoneReport>,
        pc: &PcReport,
    ) -> (Mode, EngineKind) {
        let effective = self.select(phone, pc);
        if effective == Mode::PcOnly {
            return (Mode::PcOnly, EngineKind::Pc);
        }
        if TASK_PC_ONLY.contains(&task_type) {
            return (effective, EngineKind::Pc);
        }
        if phone.is_some_and(Self::phone_usable) {
            return (effective, EngineKind::Phone);
        }
        (Mode::PcOnly, EngineKind::Pc)
    }

    /// Stima il motore più veloce per un singolo compito, dati i token al secondo misurati.
    /// Restituisce il motore e una ragione leggibile.
    pub fn fastest_engine(phone: Option<&PhoneReport>, pc: &PcReport) -> (EngineKind, String) {
        let phone_fast = phone.is_some_and(|p| {
            Self::phone_usable(p) && p.tok_per_sec > pc.tok_per_sec_estimate * 1.1
        });
        if phone_fast {
            // phone_fast e' true solo se phone e' Some (is_some_and sopra).
            let p = phone.expect("telefono presente quando phone_fast e' true");
            (
                EngineKind::Phone,
                format!(
                    "telefono {:.1} tok/s vs PC {:.1} tok/s",
                    p.tok_per_sec, pc.tok_per_sec_estimate
                ),
            )
        } else {
            (
                EngineKind::Pc,
                format!(
                    "PC {:.1} tok/s (telefono non disponibile o più lento)",
                    pc.tok_per_sec_estimate
                ),
            )
        }
    }

    /// Adatta il carico alle misure del telefono: consiglia di spostare compiti sul PC se in throttling.
    pub fn adapt_load(phone: &PhoneReport) -> Adaptation {
        if Self::throttled(phone) {
            Adaptation::OffloadToPc
        } else if phone.ram_free_mb < 1024 {
            Adaptation::PreferSmallModel
        } else {
            Adaptation::Keep
        }
    }
}

/// Motore di calcolo per un singolo compito.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    Pc,
    Phone,
}

/// Consiglio di adattamento del carico in base allo stato del telefono.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adaptation {
    Keep,
    PreferSmallModel,
    OffloadToPc,
}

/// Converte le misure grezze del dispositivo in un report telefonico.
pub fn phone_report_from_metrics(
    m: &DeviceMetrics,
    tok_per_sec: f64,
    latency_ms: u64,
) -> PhoneReport {
    PhoneReport {
        connected: true,
        tok_per_sec,
        latency_ms,
        ram_free_mb: m.ram_total_mb.saturating_sub(m.ram_used_mb),
        temperature_c: m.temperature_c,
        battery_percent: m.battery_level_percent,
        battery_charging: m.battery_charging.unwrap_or(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usable_phone() -> PhoneReport {
        PhoneReport {
            connected: true,
            tok_per_sec: 40.0,
            latency_ms: 5,
            ram_free_mb: 2048,
            temperature_c: Some(36),
            battery_percent: Some(60),
            battery_charging: false,
        }
    }

    #[test]
    fn phone_only_connected_uses_phone() {
        let s = ModeScheduler::new(Mode::PhoneOnly);
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        assert_eq!(s.select(Some(&usable_phone()), &pc), Mode::PhoneOnly);
    }

    #[test]
    fn phone_only_disconnected_falls_back_to_pc() {
        let s = ModeScheduler::new(Mode::PhoneOnly);
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let mut phone = usable_phone();
        phone.connected = false;
        assert_eq!(s.select(Some(&phone), &pc), Mode::PcOnly);
    }

    #[test]
    fn throttled_phone_falls_back_to_pc() {
        let s = ModeScheduler::new(Mode::SharedRpc);
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let mut phone = usable_phone();
        phone.temperature_c = Some(48);
        assert_eq!(s.select(Some(&phone), &pc), Mode::PcOnly);
    }

    #[test]
    fn low_battery_falls_back_to_pc() {
        let s = ModeScheduler::new(Mode::SplitTasks);
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let mut phone = usable_phone();
        phone.battery_percent = Some(10);
        phone.battery_charging = false;
        assert_eq!(s.select(Some(&phone), &pc), Mode::PcOnly);
    }

    #[test]
    fn pc_only_always_stays_pc() {
        let s = ModeScheduler::new(Mode::PcOnly);
        let pc = PcReport {
            tok_per_sec_estimate: 1.0,
            ram_free_mb: 100,
        };
        assert_eq!(s.select(Some(&usable_phone()), &pc), Mode::PcOnly);
    }

    #[test]
    fn pc_continues_alone_when_phone_disconnects() {
        // Modalità condivisa: il telefono si scollega a metà sessione.
        let s = ModeScheduler::new(Mode::SharedRpc);
        let pc = PcReport {
            tok_per_sec_estimate: 25.0,
            ram_free_mb: 4096,
        };
        let mut phone = usable_phone();
        phone.connected = false;
        assert_eq!(s.select(Some(&phone), &pc), Mode::PcOnly);
    }

    #[test]
    fn fastest_engine_prefers_phone_when_measurably_faster() {
        let phone = Some(usable_phone());
        let pc = PcReport {
            tok_per_sec_estimate: 20.0,
            ram_free_mb: 8000,
        };
        let (engine, reason) = ModeScheduler::fastest_engine(phone.as_ref(), &pc);
        assert_eq!(engine, EngineKind::Phone);
        assert!(!reason.is_empty());
    }

    #[test]
    fn adaptation_offloads_when_throttled() {
        let mut phone = usable_phone();
        phone.temperature_c = Some(50);
        assert_eq!(ModeScheduler::adapt_load(&phone), Adaptation::OffloadToPc);
    }

    #[test]
    fn adaptation_prefers_small_model_on_low_ram() {
        let mut phone = usable_phone();
        phone.temperature_c = Some(36);
        phone.ram_free_mb = 600;
        assert_eq!(
            ModeScheduler::adapt_load(&phone),
            Adaptation::PreferSmallModel
        );
    }

    #[test]
    fn route_task_split_tasks_chat_to_phone() {
        let s = ModeScheduler::new(Mode::SplitTasks);
        let phone = Some(usable_phone());
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let (mode, engine) = s.route_task("chat", phone.as_ref(), &pc);
        assert_eq!(mode, Mode::SplitTasks);
        assert_eq!(engine, EngineKind::Phone);
    }

    #[test]
    fn route_task_split_tasks_summarize_to_phone() {
        let s = ModeScheduler::new(Mode::SplitTasks);
        let phone = Some(usable_phone());
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let (mode, engine) = s.route_task("summarize", phone.as_ref(), &pc);
        assert_eq!(mode, Mode::SplitTasks);
        assert_eq!(engine, EngineKind::Phone);
    }

    #[test]
    fn route_task_split_tasks_calc_to_pc() {
        let s = ModeScheduler::new(Mode::SplitTasks);
        let phone = Some(usable_phone());
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let (mode, engine) = s.route_task("calc", phone.as_ref(), &pc);
        assert_eq!(mode, Mode::SplitTasks);
        assert_eq!(engine, EngineKind::Pc);
    }

    #[test]
    fn route_task_split_tasks_code_to_pc() {
        let s = ModeScheduler::new(Mode::SplitTasks);
        let phone = Some(usable_phone());
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let (mode, engine) = s.route_task("code", phone.as_ref(), &pc);
        assert_eq!(mode, Mode::SplitTasks);
        assert_eq!(engine, EngineKind::Pc);
    }

    #[test]
    fn route_task_unknown_task_type_to_phone_when_usable() {
        let s = ModeScheduler::new(Mode::SplitTasks);
        let phone = Some(usable_phone());
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let (mode, engine) = s.route_task("translate", phone.as_ref(), &pc);
        assert_eq!(mode, Mode::SplitTasks);
        assert_eq!(engine, EngineKind::Phone);
    }

    #[test]
    fn route_task_phone_only_falls_back_to_pc() {
        let s = ModeScheduler::new(Mode::PhoneOnly);
        let mut phone = usable_phone();
        phone.connected = false;
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let (mode, engine) = s.route_task("chat", Some(&phone), &pc);
        assert_eq!(mode, Mode::PcOnly);
        assert_eq!(engine, EngineKind::Pc);
    }

    #[test]
    fn route_task_shared_rpc_throttled_falls_back_to_pc() {
        let s = ModeScheduler::new(Mode::SharedRpc);
        let mut phone = usable_phone();
        phone.temperature_c = Some(48);
        let pc = PcReport {
            tok_per_sec_estimate: 30.0,
            ram_free_mb: 8000,
        };
        let (mode, engine) = s.route_task("chat", Some(&phone), &pc);
        assert_eq!(mode, Mode::PcOnly);
        assert_eq!(engine, EngineKind::Pc);
    }

    #[test]
    fn route_task_pc_only_always_pc() {
        let s = ModeScheduler::new(Mode::PcOnly);
        let phone = Some(usable_phone());
        let pc = PcReport {
            tok_per_sec_estimate: 1.0,
            ram_free_mb: 100,
        };
        let (mode, engine) = s.route_task("chat", phone.as_ref(), &pc);
        assert_eq!(mode, Mode::PcOnly);
        assert_eq!(engine, EngineKind::Pc);
    }
}
