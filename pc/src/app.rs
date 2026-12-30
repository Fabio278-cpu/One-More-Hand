//! Applicazione PC: finestra Slint, listener TCP, pairing, scheduler e
//! runner llama.cpp locale.
//!
//! Il PC fa da server: il telefono si collega, avviene il pairing (canale
//! AES-256-GCM), poi il telefono invia `ComputeRequest`/`Metrics`/`Ping` e il
//! PC risponde con `ComputeResponse`/`Pong`. In modalità `PcOnly` l'inferenza
//! gira in locale su llama.cpp.

use crate::discovery::WifiBeacon;
use crate::runner::LlamaCliRunner;
use aes_gcm::Aes256Gcm;
use omh_core::crypto;
use omh_core::metrics::DeviceMetrics;
use omh_core::pairing::{self, Role};
use omh_core::protocol::{self};
use omh_core::scheduler;
use omh_core::{Error, Result};
use prost::Message;
use rand::random;
use slint::Weak;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

slint::include_modules!();

/// Fase del pairing vista dal PC (rispondente).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HandshakePhase {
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
            phone_metrics: "Telefono: non connesso".into(),
            phone_device_metrics: None,
            link_tx: None,
            pairing: None,
            channel: None,
            handshake: HandshakePhase::ExpectHello,
            engine_enabled: false,
            pc_device_id: format!("pc-{:x}", random::<u64>()),
            wifi_discovery_active: false,
        }
    }
}

/// Handle leggero (condivisibile tra task Tokio) della UI e dello stato.
pub struct AppShallow {
    pub ui: Weak<MainWindow>,
    pub rt: tokio::runtime::Handle,
    pub state: Arc<Mutex<AppState>>,
}

pub struct App {
    pub ui: Weak<MainWindow>,
    pub rt: tokio::runtime::Handle,
    pub state: Arc<Mutex<AppState>>,
}

impl App {
    pub fn new(rt: tokio::runtime::Handle, ui: Weak<MainWindow>) -> Self {
        Self {
            ui: ui.clone(),
            rt,
            state: Arc::new(Mutex::new(AppState::default())),
        }
    }

    pub fn shallow(&self) -> AppShallow {
        AppShallow {
            ui: self.ui.clone(),
            rt: self.rt.clone(),
            state: self.state.clone(),
        }
    }

    /// Collega i callback generati da Slint alla logica dell'app.
    pub fn bind_ui(&self, ui: &MainWindow) {
        let app = self.shallow();

        let app2 = app.clone();
        ui.on_listen_addr_changed(move |text| {
            app2.state.lock().unwrap().listen_addr = text.trim().to_string();
            log::info!("indirizzo ascolto aggiornato");
        });
        let app2 = app.clone();
        ui.on_phone_addr_changed(move |text| {
            app2.state.lock().unwrap().phone_addr = text.trim().to_string();
            log::info!("indirizzo telefono aggiornato");
        });
        let app2 = app.clone();
        ui.on_llama_cli_path_changed(move |text| {
            app2.state.lock().unwrap().llama_cli_path = text.trim().to_string();
            log::info!("percorso llama-cli aggiornato");
        });
        let app2 = app.clone();
        ui.on_model_path_changed(move |text| {
            app2.state.lock().unwrap().model_path = text.trim().to_string();
            log::info!("percorso modello aggiornato");
        });

        let app = self.shallow();
        ui.on_send_prompt(move |text| {
            let s = text.trim().to_string();
            if s.is_empty() {
                return;
            }
            let app = app.clone();
            let ui = app.ui.clone();
            let rt = app.rt.clone();
            rt.clone().spawn(async move {
                if let Err(e) = App::run_send_prompt(app.clone(), ui, &s).await {
                    log::error!("invio prompt: {e}");
                }
            });
        });

        let app = self.shallow();
        ui.on_select_mode(move |mode_str| {
            let mut st = app.state.lock().unwrap();
            let mode = mode_str.parse().unwrap_or(scheduler::Mode::PcOnly);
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
            let ui = app.ui.clone();
            let rt = app.rt.clone();
            rt.spawn(async move {
                let _ = AppShallow::send_raw_result(
                    app.state.clone(),
                    false,
                    "Chiusura richiesta dal PC.",
                );
                AppShallow::mark_disconnected(&app);
                let _ = ui.upgrade_in_event_loop(|u| {
                    u.set_status_text("Motore fermo".into());
                    u.set_phone_connected(false);
                });
            });
        });

        let app = self.shallow();
        ui.on_pairing_confirm(move || {
            let mut st = app.state.lock().unwrap();
            let (sas, confirm) = if let Some(p) = st.pairing.as_mut() {
                p.user_confirmed();
                let sas = p.sas_string.clone().unwrap_or_default();
                let confirm = p.confirm_message();
                (sas, confirm)
            } else {
                (String::new(), None)
            };
            drop(st);
            if confirm.is_some() {
                log::info!("SAS confermato dall'utente: {sas}");
                if let Some(confirm) = confirm {
                    let _ = AppShallow::send_raw(
                        app.state.clone(),
                        &protocol::PairConfirm {
                            sas_confirm: confirm.sas_confirm,
                        },
                    );
                }
            } else {
                log::warn!("nessun pairing in corso");
            }
            let ui = app.ui.clone();
            let _ = ui.upgrade_in_event_loop(move |u| {
                u.set_status_text(
                    "SAS confermato. In attesa della conferma dal telefono...".into(),
                );
            });
        });

        let app = self.shallow();
        ui.on_pairing_reject(move || {
            let _ = AppShallow::send_raw_result(
                app.state.clone(),
                false,
                "Abbinamento rifiutato dal PC.",
            );
            AppShallow::mark_disconnected(&app);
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
        let rt = self.rt.clone();
        rt.clone().spawn(async move {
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
                    rt.spawn(async move {
                        if let Err(e) = beacon.run(&pc_device_id, &pc_name, tcp_port).await {
                            log::error!("beacon Wi-Fi terminato: {e}");
                        }
                    });
                    let mut st = app.state.lock().unwrap();
                    st.wifi_discovery_active = true;
                    drop(st);
                    log::info!(
                        "beacon Wi-Fi attivo su porta UDP {}",
                        crate::discovery::BEACON_PORT
                    );
                }
                Err(e) => log::warn!("impossibile avviare beacon Wi-Fi: {e}"),
            }

            loop {
                match listener.accept().await {
                    Ok((stream, peer)) => {
                        let app = app.clone();
                        rt.spawn(async move {
                            if let Err(e) = app.handle_connection(stream).await {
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
    async fn run_send_prompt(app: AppShallow, ui: Weak<MainWindow>, prompt: &str) -> Result<()> {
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
                    let _ = ui.upgrade_in_event_loop(move |u| u.set_chat_text(text.into()));
                }
                Err(e) => {
                    let _ = ui.upgrade_in_event_loop(move |u| {
                        u.set_chat_text(
                            format!("{}\nerrore llama-cli: {e}", u.get_chat_text()).into(),
                        );
                    });
                }
            }
            return Ok(());
        }

        // Inoltro al telefono (RPC cifrato).
        if !app.state.lock().unwrap().phone_connected {
            let _ = ui.upgrade_in_event_loop(move |u| {
                u.set_chat_text(
                    format!(
                        "{}\ntelefono non connesso: il prompt resta in locale (attiva PcOnly).",
                        u.get_chat_text()
                    )
                    .into(),
                );
            });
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
        let _ = AppShallow::send_raw(app.state.clone(), &msg);
        let prompt = prompt.to_string();
        let _ = ui.upgrade_in_event_loop(move |u| {
            u.set_chat_text(
                format!(
                    "{}\n> {}\n[in attesa di risposta dal telefono...]",
                    u.get_chat_text(),
                    prompt
                )
                .into(),
            );
        });
        Ok(())
    }
}

impl AppShallow {
    /// Gestisce una connessione TCP entrante (il telefono).
    async fn handle_connection(self, stream: TcpStream) -> Result<()> {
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
        let _ = self.ui.upgrade_in_event_loop(|u| {
            u.set_phone_connected(true);
            u.set_status_text("Telefono collegato".into());
        });

        // Ping periodico per misurare la velocità del collegamento.
        let ping = self.clone();
        self.rt.spawn(async move {
            let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(3));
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
                            // PairResult è l'ultimo messaggio del pairing: viaggia
                            // in chiaro (canale non ancora attivo) da entrambi i peer.
                            if payload.first() == Some(&0x08) {
                                if let Ok(msg) = protocol::PairResult::decode(&payload[..]) {
                                    if msg.ok {
                                        self.ui_log("PairResult ricevuto (chiaro): pairing completato");
                                        let _ = self.ui.upgrade_in_event_loop(|u| u.set_status_text("Abbinamento completato.".into()));
                                    } else {
                                        self.ui_log(&format!("PairResult: {}", msg.reason));
                                        self.mark_disconnected();
                                    }
                                    continue;
                                }
                            }
                            let payload = self.maybe_decrypt(&payload)?;
                            AppShallow::dispatch(&self, &payload)?;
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
                    let hello: protocol::Hello = Message::decode(payload)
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
                    let _ = self.ui.upgrade_in_event_loop(|u| {
                        u.set_pairing_visible(true);
                        u.set_sas_text(sas.into());
                        u.set_status_text("Abbinamento: confronta il SAS sul telefono".into());
                    });
                    return self.send_frame(&omh_core::protocol::encode_frame(&ack));
                }
                HandshakePhase::ExpectPairRequest => {
                    let req: protocol::PairRequest = Message::decode(payload)
                        .map_err(|e| Error::Protocol(format!("PairRequest atteso: {e}")))?;
                    let pairing = st
                        .pairing
                        .as_mut()
                        .ok_or(Error::Pairing("stato pairing mancante".into()))?;
                    let resp = pairing.handle_pair_request(&req, vec![])?;
                    let sas = pairing.sas_string.clone().unwrap_or_default();
                    st.handshake = HandshakePhase::ExpectPairConfirm;
                    drop(st);
                    self.ui_log("PairRequest ricevuto, PairResponse inviato");
                    let _ = self
                        .ui
                        .upgrade_in_event_loop(|u| u.set_sas_text(sas.into()));
                    return self.send_frame(&omh_core::protocol::encode_frame(&resp));
                }
                HandshakePhase::ExpectPairConfirm => {
                    let confirm: protocol::PairConfirm = Message::decode(payload)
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
                        let _ = self.ui.upgrade_in_event_loop(|u| {
                            u.set_pairing_visible(false);
                            u.set_status_text(
                                "Abbinamento riuscito. Canale cifrato attivo.".into(),
                            );
                        });
                        // 3. PairResult è l'ultimo messaggio del pairing: va in chiaro
                        return AppShallow::send_raw_result(
                            self.state.clone(),
                            true,
                            "Abbinamento riuscito.",
                        );
                    } else {
                        self.ui_log("conferma telefono NON verificata");
                        let _ = self.ui.upgrade_in_event_loop(|u| {
                            u.set_status_text("Abbinamento fallito: SAS non corrispondente.".into())
                        });
                        return AppShallow::send_raw_result(
                            self.state.clone(),
                            false,
                            "SAS non corrispondente.",
                        );
                    }
                }
                HandshakePhase::Done => unreachable!(),
            }
        }

        // Fase stabilita.
        if let Ok(msg) = protocol::ComputeResponse::decode(payload) {
            drop(st);
            self.on_compute_response(&msg);
            return Ok(());
        }
        if let Ok(msg) = protocol::ComputeRequest::decode(payload) {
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
        if let Ok(msg) = protocol::Metrics::decode(payload) {
            drop(st);
            self.on_metrics(&msg);
            return Ok(());
        }
        if let Ok(msg) = protocol::Ping::decode(payload) {
            let _ = self.send_raw_proto(&protocol::Pong {
                timestamp_ms: msg.timestamp_ms,
            });
            drop(st);
            return Ok(());
        }
        if let Ok(_msg) = protocol::Pong::decode(payload) {
            drop(st);
            return Ok(());
        }
        if protocol::Disconnect::decode(payload).is_ok() {
            drop(st);
            self.mark_disconnected();
            return Ok(());
        }
        if let Ok(msg) = protocol::ComputeRequest::decode(payload) {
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

    // --- helper ---

    fn ui_log(&self, msg: &str) {
        let mut st = self.state.lock().unwrap();
        st.logs.push(msg.to_string());
        st.logs.truncate(200);
        let text = st.logs.join("\n");
        let ui = self.ui.clone();
        let _ = ui.upgrade_in_event_loop(move |u| u.set_log_text(text.into()));
    }

    fn send_frame(&self, payload: &[u8]) -> Result<()> {
        let (tx, channel) = {
            let st = self.state.lock().unwrap();
            let tx = st.link_tx.as_ref().ok_or(Error::ConnectionClosed)?;
            let channel = st
                .channel
                .as_ref()
                .map(|c| (c.cipher.clone(), c.fixed_nonce, c.tx_seq));
            (tx.clone(), channel)
        };
        let payload = match channel {
            Some((cipher, fixed, seq)) => {
                let encrypted = crypto::encrypt(&cipher, seq, &fixed, payload)?;
                if let Ok(mut st) = self.state.lock() {
                    if let Some(c) = st.channel.as_mut() {
                        c.tx_seq = seq.wrapping_add(1);
                    }
                }
                encrypted
            }
            _ => payload.to_vec(),
        };
        tx.send(payload).map_err(|_| Error::ConnectionClosed)
    }

    fn send_raw(state: Arc<Mutex<AppState>>, msg: &impl prost::Message) -> Result<()> {
        let st = state.lock().unwrap();
        let tx = st.link_tx.as_ref().ok_or(Error::ConnectionClosed)?;
        let tx = tx.clone();
        drop(st);
        let payload = omh_core::protocol::encode_frame(msg);
        tx.send(payload).map_err(|_| Error::ConnectionClosed)
    }

    fn send_raw_proto(&self, msg: &impl prost::Message) -> Result<()> {
        self.send_frame(&omh_core::protocol::encode_frame(msg))
    }

    fn send_raw_result(state: Arc<Mutex<AppState>>, ok: bool, reason: &str) -> Result<()> {
        let st = state.lock().unwrap();
        let tx = st.link_tx.as_ref().ok_or(Error::ConnectionClosed)?;
        let tx = tx.clone();
        drop(st);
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
        let _ = self
            .ui
            .upgrade_in_event_loop(move |u| u.set_chat_text(text.into()));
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
        let _ = self
            .ui
            .upgrade_in_event_loop(move |u| u.set_phone_metrics(txt.into()));
    }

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
        self.ui_log("telefono disconnesso");
        let _ = self.ui.upgrade_in_event_loop(|u| {
            u.set_phone_connected(false);
            u.set_status_text("Telefono disconnesso".into());
            u.set_pairing_visible(false);
            u.set_phone_metrics("Telefono: non connesso".into());
        });
    }
}

impl Clone for AppShallow {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            rt: self.rt.clone(),
            state: self.state.clone(),
        }
    }
}
