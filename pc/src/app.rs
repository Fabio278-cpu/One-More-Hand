//! Applicazione PC: finestra Slint, listener TCP, pairing, scheduler e
//! runner llama.cpp locale.
//!
//! Il PC fa da server: il telefono si collega, avviene il pairing (canale
//! AES-256-GCM), poi il telefono invia `ComputeRequest`/`Metrics`/`Ping` e il
//! PC risponde con `ComputeResponse`/`Pong`. In modalità `PcOnly` l'inferenza
//! gira in locale su llama.cpp.
//
//! Nota su slint 1.9.2: il `MainWindowHandle` generato non e' `Send` (tipo
//! single-thread), quindi la UI viene toccata solo sul thread principale: i
//! task tokio (worker) inviano `UiCommand` attraverso un canale mpsc e un
//! `slint::Timer` sul thread UI li applica.

use crate::discovery::{self, WifiBeacon};
use crate::runner::LlamaCliRunner;
use crate::MainWindow;
use aes_gcm::Aes256Gcm;
use omh_core::crypto;
use omh_core::error::Error;
use omh_core::metrics::DeviceMetrics;
use omh_core::pairing::{self, Role};
use omh_core::protocol;
use omh_core::scheduler;
use omh_core::Result;
use prost::Message;
use rand::random;
use slint::SharedString;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time;

/// Comandi che i worker thread inviano al thread UI.
#[derive(Clone)]
pub enum UiCommand {
    StatusText(String),
    ChatText(String),
    SasText(String),
    PairingVisible(bool),
    PhoneConnected(bool),
    PhoneMetrics(String),
    Log(String),
}

/// Fase del pairing vista dal PC (rispondente).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HandshakePhase {
    ExpectHello,
    ExpectPairRequest,
    ExpectPairConfirm,
    Done,
}

/// Canale cifrato attivo dopo il pairing.
#[derive(Clone)]
pub struct Channel {
    pub cipher: Aes256Gcm,
    pub fixed_nonce: [u8; 8],
    pub tx_seq: u32,
    pub rx_seq: u32,
}

pub struct AppState {
    pub listen_addr: String,
    pub phone_addr: String,
    pub llama_cli_path: String,
    pub model_path: String,
    pub mode: scheduler::Mode,
    pub mode_label: String,
    pub phone_connected: bool,
    pub phone_id: String,
    pub status_text: String,
    pub chat: Vec<String>,
    pub logs: Vec<String>,
    pub pairing_visible: bool,
    pub sas_text: String,
    pub phone_metrics: String,
    /// Ultime misure grezze del telefono, usate per costruire il PhoneReport dello scheduler.
    pub phone_device_metrics: Option<DeviceMetrics>,
    pub link_tx: Option<mpsc::UnboundedSender<Vec<u8>>>,
    pub pairing: Option<pairing::Pairing>,
    pub channel: Option<Channel>,
    pub handshake: HandshakePhase,
    pub engine_enabled: bool,
    /// ID univoco del PC usato nel beacon Wi-Fi.
    pub pc_device_id: String,
    /// Beacon Wi-Fi attivo (scoperta in rete locale).
    pub wifi_discovery_active: bool,
    /// Canale verso il thread UI (slint 1.9.2: MainWindowHandle non e' Send).
    pub ui_tx: Option<mpsc::UnboundedSender<UiCommand>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            listen_addr: "0.0.0.0:8764".into(),
            phone_addr: "127.0.0.1:8764".into(),
            llama_cli_path: "".into(),
            model_path: "".into(),
            mode: scheduler::Mode::PcOnly,
            mode_label: scheduler::Mode::PcOnly.label_it().into(),
            phone_connected: false,
            phone_id: String::new(),
            status_text: "Server in attesa di connessione".into(),
            chat: Vec::new(),
            logs: Vec::new(),
            pairing_visible: false,
            sas_text: String::new(),
            phone_metrics: "Telefono: non connesso".into(),
            phone_device_metrics: None,
            link_tx: None,
            pairing: None,
            channel: None,
            handshake: HandshakePhase::ExpectHello,
            engine_enabled: false,
            pc_device_id: format!("pc-{:x}", random::<u64>()),
            wifi_discovery_active: false,
            ui_tx: None,
        }
    }
}

/// Handle leggero (condivisibile tra task Tokio) dello stato dell'app.
/// NON contiene l'handle Slint (non e' Send su slint 1.9.2).
pub struct AppShallow {
    pub rt: tokio::runtime::Handle,
    pub state: Arc<Mutex<AppState>>,
}

pub struct App {
    pub ui: MainWindow,
    pub rt: tokio::runtime::Handle,
    pub state: Arc<Mutex<AppState>>,
    pub runner: LlamaCliRunner,
    pub ui_rx: mpsc::UnboundedReceiver<UiCommand>,
}

impl App {
    pub fn new(rt: tokio::runtime::Handle, ui: MainWindow) -> Self {
        let (ui_tx, ui_rx) = mpsc::unbounded_channel();
        let mut st = AppState::default();
        st.ui_tx = Some(ui_tx.clone());
        Self {
            ui,
            rt,
            state: Arc::new(Mutex::new(st)),
            runner: LlamaCliRunner::new(""),
            ui_rx,
        }
    }

    pub fn shallow(&self) -> AppShallow {
        AppShallow {
            rt: self.rt.clone(),
            state: self.state.clone(),
        }
    }

    /// Collega i callback generati da Slint alla logica dell'app.
    pub fn bind_ui(&self, ui: &MainWindow) {
        let app = self.shallow();

        // Nessun campo di configurazione e' editabile dall'UI (display-only):
        // non servono binding on_*_changed sulle proprietà.

        ui.on_send_prompt(move |text: SharedString| {
            let s = text.trim().to_string();
            if s.is_empty() {
                return;
            }
            let app = app.clone();
            let rt = app.rt.clone();
            rt.spawn(async move {
                if let Err(e) = App::run_send_prompt(app, &s).await {
                    log::error!("invio prompt: {e}");
                }
            });
        });

        let app = self.shallow();
        ui.on_select_mode(move |mode_str: SharedString| {
            let mut st = app.state.lock().unwrap();
            let mode = scheduler::Mode::from_str(&mode_str).unwrap_or(scheduler::Mode::PcOnly);
            st.mode = mode;
            st.mode_label = mode.label_it().into();
            let name = mode.label_it().to_string();
            drop(st);
            log::info!("modalità esecuzione: {name}");
        });

        let app = self.shallow();
        ui.on_toggle_engine(move || {
            let mut st = app.state.lock().unwrap();
            if !st.phone_connected {
                drop(st);
                log::warn!("nessun telefono collegato: motore non attivato");
                return;
            }
            st.engine_enabled = !st.engine_enabled;
            let on = st.engine_enabled;
            drop(st);
            log::info!(
                "motore telefono {}",
                if on { "attivato" } else { "disattivato" }
            );
        });

        let app = self.shallow();
        ui.on_stop_engine(move || {
            let app = app.clone();
            let rt = app.rt.clone();
            rt.spawn(async move {
                app.mark_disconnected();
                app.notify(UiCommand::StatusText("Motore fermo".into()));
            });
        });

        let app = self.shallow();
        ui.on_pairing_confirm(move || {
            let mut st = app.state.lock().unwrap();
            if let Some(p) = st.pairing.as_mut() {
                p.user_confirmed();
                let sas = p.sas_string.clone().unwrap_or_default();
                let confirm = p.confirm_message();
                drop(st);
                log::info!("SAS confermato dall'utente: {sas}");
                if let Some(confirm) = confirm {
                    let _ = app.send_raw(&protocol::PairConfirm {
                        sas_confirm: confirm.sas_confirm,
                    });
                }
                app.notify(UiCommand::StatusText(
                    "SAS confermato. In attesa della conferma dal telefono...".into(),
                ));
            } else {
                drop(st);
                log::warn!("nessun pairing in corso");
            }
        });

        let app = self.shallow();
        ui.on_pairing_reject(move || {
            let _ = app.send_raw_result(false, "Abbinamento rifiutato dal PC.");
            app.mark_disconnected();
            log::info!("pairing rifiutato dall'utente");
        });

        ui.on_refresh_metrics(move || {
            log::info!("aggiornamento metriche: il telefono invia periodicamente Misure");
        });
    }

    /// Avvia il listener TCP (task in background) e il beacon Wi-Fi di scoperta.
    pub fn start_server(&self) -> Result<()> {
        let addr = self.state.lock().unwrap().listen_addr.clone();
        let tcp_port: u16 = addr
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse().ok())
            .unwrap_or(8764);
        let app = self.shallow();
        self.rt.clone().spawn(async move {
            let listener = match TcpListener::bind(&addr).await {
                Ok(l) => l,
                Err(e) => {
                    log::error!("impossibile ascoltare su {addr}: {e}");
                    return;
                }
            };
            log::info!("listener TCP attivo su {addr}");

            // Avvia il beacon Wi-Fi per scoperta in rete locale.
            let pc_device_id = { app.state.lock().unwrap().pc_device_id.clone() };
            let pc_name = "One More Hand PC".to_string();
            match WifiBeacon::new(tcp_port).await {
                Ok(beacon) => {
                    app.rt.spawn(async move {
                        if let Err(e) = beacon.run(&pc_device_id, &pc_name, tcp_port).await {
                            log::error!("beacon Wi-Fi terminato: {e}");
                        }
                    });
                    let mut st = app.state.lock().unwrap();
                    st.wifi_discovery_active = true;
                    drop(st);
                    log::info!(
                        "beacon Wi-Fi attivo su porta UDP {}",
                        discovery::BEACON_PORT
                    );
                }
                Err(e) => log::warn!("impossibile avviare beacon Wi-Fi: {e}"),
            }

            loop {
                match listener.accept().await {
                    Ok((stream, peer)) => {
                        let app = app.clone();
                        let app_conn = app.clone();
                        app.rt.spawn(async move {
                            if let Err(e) = app_conn.handle_connection(stream).await {
                                log::error!("connessione da {peer} terminata: {e}");
                            }
                        });
                    }
                    Err(e) => log::error!("errore accept: {e}"),
                }
            }
        });
        Ok(())
    }

    /// Esegue un prompt: locale in PcOnly, altrimenti inoltro al telefono
    /// secondo la modalità selezionata dallo scheduler.
    async fn run_send_prompt(app: AppShallow, prompt: &str) -> Result<()> {
        let (mode, model_path, cli_path) = {
            let st = app.state.lock().unwrap();
            (st.mode, st.model_path.clone(), st.llama_cli_path.clone())
        };

        // Costruisce i report per lo scheduler.
        let phone_report = {
            let st = app.state.lock().unwrap();
            st.phone_device_metrics.as_ref().and_then(|m| {
                if st.phone_connected {
                    Some(scheduler::phone_report_from_metrics(m, 0.0, 0))
                } else {
                    None
                }
            })
        };
        let pc_report = scheduler::PcReport {
            tok_per_sec_estimate: 20.0,
            ram_free_mb: 4096,
        };
        let sched = scheduler::ModeScheduler::new(mode);
        let (effective_mode, engine) = sched.route_task("chat", phone_report.as_ref(), &pc_report);

        if effective_mode == scheduler::Mode::PcOnly || engine == scheduler::EngineKind::Pc {
            let runner = LlamaCliRunner::new(cli_path);
            match runner.infer(&model_path, prompt, 128, 0.7).await {
                Ok(res) => {
                    let line = format!(
                        "One More Hand (PC) [{:.1} ms/tok]: {}",
                        res.ms_per_token, res.text
                    );
                    let chat = app.state.lock().unwrap().chat.clone();
                    drop(app.state.lock().unwrap());
                    let mut chat = chat;
                    chat.push(format!("> {prompt}"));
                    chat.push(line);
                    let text = chat.join("\n");
                    app.notify(UiCommand::ChatText(text));
                }
                Err(e) => {
                    app.notify(UiCommand::ChatText(format!("errore llama-cli: {e}").into()));
                }
            }
            return Ok(());
        }

        // Inoltro al telefono (RPC cifrato).
        if !app.state.lock().unwrap().phone_connected {
            app.notify(UiCommand::ChatText(
                "telefono non connesso: il prompt resta in locale (attiva PcOnly).".into(),
            ));
            return Ok(());
        }

        let mut params = HashMap::new();
        params.insert("n_predict".into(), "128".into());
        params.insert("temperature".into(), "0.7".into());
        let msg = protocol::ComputeRequest {
            task_type: "chat".into(),
            prompt: prompt.as_bytes().to_vec(),
            params,
            timeout_ms: 60000,
        };
        let _ = app.send_raw(&msg);
        app.notify(UiCommand::ChatText(
            format!("\n> {prompt}\n[in attesa di risposta dal telefono...]").into(),
        ));
        Ok(())
    }
}

impl AppShallow {
    /// Canale verso il thread UI.
    fn ui_tx(&self) -> mpsc::UnboundedSender<UiCommand> {
        self.state
            .lock()
            .unwrap()
            .ui_tx
            .clone()
            .expect("ui_tx inizializzato in App::new")
    }

    /// Invia un comando al thread UI (errore ignorato se il canale e' chiuso).
    fn notify(&self, cmd: UiCommand) {
        let _ = self.ui_tx().send(cmd);
    }

    /// Registra un messaggio nel log dell'interfaccia.
    fn ui_log(&self, msg: &str) {
        let mut st = self.state.lock().unwrap();
        st.logs.push(msg.to_string());
        st.logs.truncate(200);
        let text = st.logs.join("\n");
        drop(st);
        self.notify(UiCommand::Log(text));
    }

    /// Segnala la disconnessione del telefono al thread UI e allo stato.
    fn mark_disconnected(&self) {
        let mut st = self.state.lock().unwrap();
        st.phone_connected = false;
        st.channel = None;
        st.pairing = None;
        st.handshake = HandshakePhase::ExpectHello;
        st.engine_enabled = false;
        st.status_text = "Telefono disconnesso".into();
        st.phone_metrics = "Telefono: non connesso".into();
        st.phone_device_metrics = None;
        drop(st);
        self.notify(UiCommand::PhoneConnected(false));
        self.notify(UiCommand::PairingVisible(false));
        self.notify(UiCommand::StatusText("Telefono disconnesso".into()));
        self.notify(UiCommand::PhoneMetrics("Telefono: non connesso".into()));
        self.ui_log("telefono disconnesso");
    }

    /// Invia un payload cifrato (o in chiaro se il canale non e' ancora attivo).
    fn send_frame(&self, payload: &[u8]) -> Result<()> {
        let (tx, channel) = {
            let st = self.state.lock().unwrap();
            let tx = st
                .link_tx
                .as_ref()
                .cloned()
                .ok_or(Error::ConnectionClosed)?;
            let channel = st.channel.clone();
            (tx, channel)
        };
        let payload = match channel {
            Some(c) => {
                let encrypted = crypto::encrypt(&c.cipher, c.tx_seq, &c.fixed_nonce, payload)?;
                if let Ok(mut st) = self.state.lock() {
                    if let Some(c) = st.channel.as_mut() {
                        c.tx_seq = c.tx_seq.wrapping_add(1);
                    }
                }
                encrypted
            }
            None => payload.to_vec(),
        };
        tx.send(payload).map_err(|_| Error::ConnectionClosed)
    }

    fn send_raw(&self, msg: &impl prost::Message) -> Result<()> {
        let tx = {
            let st = self.state.lock().unwrap();
            st.link_tx
                .as_ref()
                .cloned()
                .ok_or(Error::ConnectionClosed)?
        };
        let payload = omh_core::protocol::encode_frame(msg);
        tx.send(payload).map_err(|_| Error::ConnectionClosed)
    }

    fn send_raw_proto(&self, msg: &impl prost::Message) -> Result<()> {
        self.send_frame(&omh_core::protocol::encode_frame(msg))
    }

    /// Invia un `PairResult` in chiaro (ultimo messaggio del pairing).
    fn send_raw_result(&self, ok: bool, reason: &str) -> Result<()> {
        let tx = {
            let st = self.state.lock().unwrap();
            st.link_tx
                .as_ref()
                .cloned()
                .ok_or(Error::ConnectionClosed)?
        };
        let payload = omh_core::protocol::encode_frame(&protocol::PairResult {
            ok,
            reason: reason.into(),
        });
        tx.send(payload).map_err(|_| Error::ConnectionClosed)
    }

    fn maybe_decrypt(&self, payload: &[u8]) -> Result<Vec<u8>> {
        let st = self.state.lock().unwrap();
        let channel = st.channel.clone();
        drop(st);
        match channel {
            Some(c) => {
                let seq = c.rx_seq;
                let pt = crypto::decrypt(&c.cipher, seq, &c.fixed_nonce, payload)?;
                if let Ok(mut st) = self.state.lock() {
                    if let Some(c) = st.channel.as_mut() {
                        c.rx_seq = seq.wrapping_add(1);
                    }
                }
                Ok(pt)
            }
            None => Ok(payload.to_vec()),
        }
    }

    fn on_compute_response(&self, msg: &protocol::ComputeResponse) {
        let text = String::from_utf8_lossy(&msg.result);
        let line = format!(
            "Telefono ({}) [{} tok, {:.1} ms/tok]: {}",
            msg.engine, msg.tokens, msg.ms_per_token, text
        );
        self.ui_log(&line);
        let mut st = self.state.lock().unwrap();
        st.chat.push(line.clone());
        st.chat.truncate(500);
        let text = st.chat.join("\n");
        drop(st);
        self.notify(UiCommand::ChatText(text));
    }

    /// Gestisce una ComputeRequest entrante dal telefono: esegue l'inferenza
    /// in locale su llama.cpp e risponde con ComputeResponse cifrato.
    async fn on_compute_request_async(&self, msg: &protocol::ComputeRequest) -> Result<()> {
        let (model_path, cli_path) = {
            let st = self.state.lock().unwrap();
            (st.model_path.clone(), st.llama_cli_path.clone())
        };
        let runner = LlamaCliRunner::new(cli_path);
        let text = String::from_utf8_lossy(&msg.prompt);
        let n_predict: i32 = msg
            .params
            .get("n_predict")
            .and_then(|v| v.parse().ok())
            .unwrap_or(128);
        let temperature: f32 = msg
            .params
            .get("temperature")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.7);
        match runner
            .infer(&model_path, &text, n_predict, temperature)
            .await
        {
            Ok(res) => {
                let response = protocol::ComputeResponse {
                    task_type: msg.task_type.clone(),
                    result: res.text.into_bytes(),
                    tokens: res.tokens,
                    ms_per_token: res.ms_per_token,
                    engine: "PC".into(),
                };
                let payload = omh_core::protocol::encode_frame(&response);
                self.send_frame(&payload)?;
                self.ui_log(&format!(
                    "ComputeRequest eseguito in locale (task {})",
                    msg.task_type
                ));
            }
            Err(e) => {
                self.ui_log(&format!("ComputeRequest fallito in locale: {e}"));
                let response = protocol::ComputeResponse {
                    task_type: msg.task_type.clone(),
                    result: format!("errore: {e}").into_bytes(),
                    tokens: -1,
                    ms_per_token: 0.0,
                    engine: "PC (errore)".into(),
                };
                let payload = omh_core::protocol::encode_frame(&response);
                let _ = self.send_frame(&payload);
            }
        }
        Ok(())
    }

    fn on_metrics(&self, msg: &protocol::Metrics) {
        let m = DeviceMetrics::from_proto(msg);
        let batt = m
            .battery_level_percent
            .map_or("?".into(), |p| format!("{p}%"));
        let temp = m.temperature_c.map_or("?".into(), |t| format!("{t}°C"));
        let txt = format!(
            "RAM {}/{} MB | CPU {:.0}% | Batteria {} | Temp {} | Collegamento {:.1} MB/s | {}",
            m.ram_used_mb,
            m.ram_total_mb,
            m.cpu_percent,
            batt,
            temp,
            m.conn_mbps,
            if m.battery_charging.unwrap_or(false) {
                "in carica"
            } else {
                "scarica"
            }
        );
        let mut st = self.state.lock().unwrap();
        st.phone_metrics = txt.clone();
        st.phone_device_metrics = Some(m.clone());
        drop(st);
        self.notify(UiCommand::PhoneMetrics(txt));
    }

    /// Gestisce una connessione TCP entrante (il telefono).
    async fn handle_connection(&self, stream: TcpStream) -> Result<()> {
        let (mut rx, mut tx) = stream.into_split();
        let peer = rx.peer_addr()?;
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();

        {
            let mut st = self.state.lock().unwrap();
            st.link_tx = Some(out_tx.clone());
            st.phone_connected = true;
            st.phone_id = peer.to_string();
            st.status_text = format!("Telefono collegato: {peer}");
            st.handshake = HandshakePhase::ExpectHello;
        }
        self.ui_log("telefono collegato");
        self.notify(UiCommand::PhoneConnected(true));
        self.notify(UiCommand::StatusText("Telefono collegato".into()));

        // Ping periodico per misurare la velocita del collegamento.
        let ping = self.clone();
        self.rt.spawn(async move {
            let mut interval = time::interval(Duration::from_secs(3));
            loop {
                interval.tick().await;
                let _ = ping.send_raw_proto(&protocol::Ping {
                    timestamp_ms: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as i64,
                });
            }
        });

        let mut buf = bytes::BytesMut::new();
        loop {
            tokio::select! {
                res = omh_core::transport::read_frame(&mut rx, &mut buf) => {
                    match res {
                        Ok(payload) => {
                            // PairResult e' l'ultimo messaggio del pairing: viaggia
                            // in chiaro (canale non ancora attivo) da entrambi i peer.
                            if payload.first() == Some(&0x08) {
                                if let Ok(msg) = protocol::PairResult::decode(&payload[..]) {
                                    if msg.ok {
                                        self.ui_log("PairResult ricevuto (chiaro): pairing completato");
                                        self.notify(UiCommand::StatusText("Abbinamento completato.".into()));
                                    } else {
                                        self.ui_log(&format!("PairResult: {}", msg.reason));
                                        self.mark_disconnected();
                                    }
                                    continue;
                                }
                            }
                            let payload = self.maybe_decrypt(&payload)?;
                            self.dispatch(&payload)?;
                        }
                        Err(Error::ConnectionClosed) => break,
                        Err(e) => {
                            log::error!("errore frame da {peer}: {e}");
                            break;
                        }
                    }
                }
                Some(frame) = out_rx.recv() => {
                    if let Err(e) = tx.write_all(&frame).await {
                        log::error!("scrittura frame a {peer}: {e}");
                        break;
                    }
                    tx.flush().await?;
                }
            }
        }

        self.mark_disconnected();
        Ok(())
    }

    /// Decodifica e gestisce un payload ricevuto dal telefono.
    fn dispatch(&self, payload: &[u8]) -> Result<()> {
        let mut st = self.state.lock().unwrap();

        // Fase di handshake (PC = rispondente).
        if st.channel.is_none() {
            match st.handshake {
                HandshakePhase::ExpectHello => {
                    let hello: protocol::Hello = Message::decode(&payload[..])
                        .map_err(|e| Error::Protocol(format!("Hello atteso: {e}")))?;
                    let mut p = pairing::Pairing::new(Role::Responder);
                    let ack = p.respond_to_hello(
                        &hello,
                        vec![],
                        "PC".into(),
                        std::env::consts::OS.to_string(),
                    );
                    let sas = p.sas_string.clone().unwrap_or_default();
                    st.pairing = Some(p);
                    st.handshake = HandshakePhase::ExpectPairRequest;
                    drop(st);
                    self.ui_log(&format!("pairing avviato, SAS: {sas}"));
                    self.notify(UiCommand::PairingVisible(true));
                    self.notify(UiCommand::SasText(sas.into()));
                    self.notify(UiCommand::StatusText(
                        "Abbinamento: confronta il SAS sul telefono".into(),
                    ));
                    return self.send_frame(&omh_core::protocol::encode_frame(&ack));
                }
                HandshakePhase::ExpectPairRequest => {
                    let req: protocol::PairRequest = Message::decode(&payload[..])
                        .map_err(|e| Error::Protocol(format!("PairRequest atteso: {e}")))?;
                    let pairing = st
                        .pairing
                        .as_mut()
                        .ok_or(Error::Pairing("stato pairing mancante".into()))?;
                    let resp = pairing.handle_pair_request(&req, vec![])?;
                    let sas = pairing.sas_string.clone().unwrap_or_default();
                    drop(st);
                    self.ui_log("PairRequest ricevuto, PairResponse inviato");
                    self.notify(UiCommand::SasText(sas.into()));
                    return self.send_frame(&omh_core::protocol::encode_frame(&resp));
                }
                HandshakePhase::ExpectPairConfirm => {
                    let confirm: protocol::PairConfirm = Message::decode(&payload[..])
                        .map_err(|e| Error::Protocol(format!("PairConfirm atteso: {e}")))?;
                    let pairing = st
                        .pairing
                        .as_mut()
                        .ok_or(Error::Pairing("stato pairing mancante".into()))?;
                    let ok = pairing.handle_pair_confirm(&confirm)?;
                    drop(st);
                    if ok {
                        self.ui_log("conferma telefono verificata");
                        // 1. il PC invia la propria PairConfirm (in chiaro, canale non ancora attivo)
                        if let Some(cm) = {
                            let mut st2 = self.state.lock().unwrap();
                            st2.pairing.as_mut().unwrap().confirm_message()
                        } {
                            let _ = self.send_frame(&omh_core::protocol::encode_frame(&cm));
                        }
                        // 2. deriva le chiavi della sessione e attiva il canale cifrato
                        let (cipher, fixed) = {
                            let st2 = self.state.lock().unwrap();
                            let p = st2.pairing.as_ref().unwrap();
                            let (shared, fixed_nonce) = p.session_keys().unwrap();
                            let pk_ours = p.our.public_bytes();
                            let pk_theirs = p.their_pubkey.as_ref().unwrap().to_bytes();
                            (
                                crypto::derive_session_key(&shared, &pk_ours, &pk_theirs)?,
                                fixed_nonce,
                            )
                        };
                        let mut st2 = self.state.lock().unwrap();
                        st2.channel = Some(Channel {
                            cipher,
                            fixed_nonce: fixed,
                            tx_seq: 0,
                            rx_seq: 0,
                        });
                        st2.handshake = HandshakePhase::Done;
                        st2.phone_connected = true;
                        st2.status_text = "Abbinamento riuscito. Canale cifrato attivo.".into();
                        drop(st2);
                        self.ui_log("pairing riuscito");
                        self.notify(UiCommand::PairingVisible(false));
                        self.notify(UiCommand::StatusText(
                            "Abbinamento riuscito. Canale cifrato attivo.".into(),
                        ));
                        // 3. PairResult e' l'ultimo messaggio del pairing: va in chiaro
                        return self.send_raw_result(true, "Abbinamento riuscito.");
                    } else {
                        self.ui_log("conferma telefono NON verificata");
                        self.notify(UiCommand::StatusText(
                            "Abbinamento fallito: SAS non corrispondente.".into(),
                        ));
                        return self.send_raw_result(false, "SAS non corrispondente.");
                    }
                }
                HandshakePhase::Done => unreachable!(),
            }
        }

        // Fase stabilita.
        if let Ok(msg) = protocol::ComputeResponse::decode(&payload[..]) {
            drop(st);
            self.on_compute_response(&msg);
            return Ok(());
        }
        if let Ok(msg) = protocol::ComputeRequest::decode(&payload[..]) {
            drop(st);
            let app = self.clone();
            let rt = self.rt.clone();
            rt.spawn(async move {
                if let Err(e) = app.on_compute_request_async(&msg).await {
                    log::error!("ComputeRequest entrante: {e}");
                }
            });
            return Ok(());
        }
        if let Ok(msg) = protocol::Metrics::decode(&payload[..]) {
            drop(st);
            self.on_metrics(&msg);
            return Ok(());
        }
        if let Ok(msg) = protocol::Ping::decode(&payload[..]) {
            let _ = self.send_raw_proto(&protocol::Pong {
                timestamp_ms: msg.timestamp_ms,
            });
            drop(st);
            return Ok(());
        }
        if let Ok(_msg) = protocol::Pong::decode(&payload[..]) {
            drop(st);
            return Ok(());
        }
        if protocol::Disconnect::decode(&payload[..]).is_ok() {
            drop(st);
            self.mark_disconnected();
            return Ok(());
        }
        if let Ok(msg) = protocol::ComputeRequest::decode(&payload[..]) {
            drop(st);
            // v1: il telefono esegue tutto; il PC risponde in locale solo in PcOnly (già gestito altrove).
            log::info!(
                "ComputeRequest ricevuto dal telefono (task {}), non gestito in questa versione",
                msg.task_type
            );
            return Ok(());
        }
        drop(st);
        Err(Error::Protocol("messaggio non riconosciuto".into()))
    }
}

impl Clone for AppShallow {
    fn clone(&self) -> Self {
        Self {
            rt: self.rt.clone(),
            state: self.state.clone(),
        }
    }
}
