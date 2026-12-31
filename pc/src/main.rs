//! Punto di ingresso dell'applicazione PC.
//!
//! La UI e' definita inline con la macro `slint::slint!` (lo stesso
//! codice e' tenuto come riferimento in `src/main_window.slint`).
//! Usare la macro inline evita lo script di build `slint-build`, il cui
//! backend-selector crasha su alcuni ambienti Windows.

slint::slint! {
    export component MainWindow inherits Window {
        width: 1200px;
        height: 760px;
        title: "One More Hand";

        in property <string> listen_addr;
        in property <string> phone_addr;
        in property <string> llama_cli_path;
        in property <string> model_path;
        in property <string> status_text;
        in property <string> chat_text;
        in property <string> sas_text;
        in property <bool> pairing_visible;
        in property <bool> phone_connected;
        in property <string> phone_metrics;
        in property <string> log_text;

        callback send_prompt(string);
        callback select_mode(string);
        callback toggle_engine();
        callback stop_engine();
        callback pairing_confirm();
        callback pairing_reject();
        callback refresh_metrics();

        // ======== Sfondo ========
        Rectangle {
            background: #12182c;
            width: parent.width;
            height: parent.height;

            // ======== Header ========
            Rectangle {
                background: #0f172a;
                width: parent.width;
                height: 56px;
                Text {
                    text: "One More Hand";
                    color: #f8fafc;
                    font-weight: 700;
                    font-size: 18px;
                    y: 16px;
                    x: 24px;
                }
                Text {
                    text: status_text;
                    color: #22d3ee;
                    font-size: 13px;
                    y: 34px;
                    x: 24px;
                }
            }

            // ======== Colonna sinistra: impostazioni ========
            Rectangle {
                y: 72px;
                x: 24px;
                width: 320px;
                height: parent.height - 72px - 24px;
                background: #1e293b;

                // --- Card: Connessione ---
                Rectangle {
                    background: #1e293b;
                    height: 150px;
                    width: parent.width;
                    Text {
                        text: "Connessione";
                        color: #f8fafc;
                        font-weight: 700;
                        font-size: 14px;
                        y: 14px;
                        x: 14px;
                    }
                    Text {
                        text: "Ascolto";
                        color: #94a3b8;
                        font-size: 11px;
                        y: 40px;
                        x: 14px;
                    }
                    Text {
                        text: listen_addr;
                        color: #cbd5e1;
                        font-size: 12px;
                        y: 53px;
                        x: 14px;
                    }
                    Text {
                        text: "Telefono";
                        color: #94a3b8;
                        font-size: 11px;
                        y: 72px;
                        x: 14px;
                    }
                    Text {
                        text: phone_addr;
                        color: #cbd5e1;
                        font-size: 12px;
                        y: 85px;
                        x: 14px;
                    }
                    Text {
                        text: phone_connected ? "connesso" : "nessun telefono";
                        color: phone_connected ? #22c55e : #ef4444;
                        font-size: 12px;
                        y: 118px;
                        x: 14px;
                    }
                }

                // --- Card: Percorsi ---
                Rectangle {
                    background: #1e293b;
                    height: 120px;
                    width: parent.width;
                    Text {
                        text: "Percorsi";
                        color: #f8fafc;
                        font-weight: 700;
                        font-size: 14px;
                        y: 14px;
                        x: 14px;
                    }
                    Text {
                        text: "llama-cli";
                        color: #94a3b8;
                        font-size: 11px;
                        y: 40px;
                        x: 14px;
                    }
                    Text {
                        text: llama_cli_path;
                        color: #cbd5e1;
                        font-size: 12px;
                        y: 53px;
                        x: 14px;
                    }
                    Text {
                        text: "modello";
                        color: #94a3b8;
                        font-size: 11px;
                        y: 76px;
                        x: 14px;
                    }
                    Text {
                        text: model_path;
                        color: #cbd5e1;
                        font-size: 12px;
                        y: 89px;
                        x: 14px;
                    }
TouchArea {
                        x: 14px;
                        y: 122px;
                        width: 130px;
                        height: 30px;
                        clicked => { refresh_metrics() }
                        Rectangle {
                            background: #334155;
                            width: parent.width;
                            height: parent.height;
                        }
                        Text {
                            text: "Ricarica metriche";
                            color: #f8fafc;
                            font-size: 12px;
                            x: 8px;
                            y: 6px;
                        }
                    }
                }

                // --- Card: Esecuzione ---
                Rectangle {
                    background: #1e293b;
                    height: 190px;
                    width: parent.width;
                    Text {
                        text: "Esecuzione";
                        color: #f8fafc;
                        font-weight: 700;
                        font-size: 14px;
                        y: 14px;
                        x: 14px;
                    }
                    Text {
                        text: "Modalita";
                        color: #94a3b8;
                        font-size: 11px;
                        y: 40px;
                        x: 14px;
                    }
                    Text {
                        text: status_text;
                        color: #cbd5e1;
                        font-size: 12px;
                        y: 53px;
                        x: 14px;
                    }
TouchArea {
                        x: 14px;
                        y: 86px;
                        width: 150px;
                        height: 30px;
                        clicked => { select_mode("PcOnly") }
                        Rectangle {
                            background: #334155;
                            width: parent.width;
                            height: parent.height;
                        }
                        Text {
                            text: "Modalita PC (PcOnly)";
                            color: #f8fafc;
                            font-size: 12px;
                            x: 8px;
                            y: 6px;
                        }
                    }
TouchArea {
                        x: 170px;
                        y: 86px;
                        width: 150px;
                        height: 30px;
                        clicked => { select_mode("Phone") }
                        Rectangle {
                            background: #334155;
                            width: parent.width;
                            height: parent.height;
                        }
                        Text {
                            text: "Modalita Telefono";
                            color: #f8fafc;
                            font-size: 12px;
                            x: 8px;
                            y: 6px;
                        }
                    }
TouchArea {
                        x: 14px;
                        y: 124px;
                        width: 150px;
                        height: 34px;
                        clicked => { if phone_connected { stop_engine() } else { toggle_engine() } }
                        Rectangle {
                            background: #334155;
                            width: parent.width;
                            height: parent.height;
                        }
                        Text {
                            text: phone_connected ? "Ferma motore" : "Attiva motore";
                            color: #f8fafc;
                            font-size: 12px;
                            x: 8px;
                            y: 6px;
                        }
                    }
TouchArea {
                        x: 14px;
                        y: 164px;
                        width: 130px;
                        height: 30px;
                        clicked => { send_prompt("") }
                        Rectangle {
                            background: #334155;
                            width: parent.width;
                            height: parent.height;
                        }
                        Text {
                            text: "Invia prompt";
                            color: #f8fafc;
                            font-size: 12px;
                            x: 8px;
                            y: 6px;
                        }
                    }
                }
            }
        }
    }
}

mod app;
mod discovery;
mod runner;

use anyhow::{Context, Result};
use app::{App, UiCommand};
use std::time::Duration;

fn main() -> Result<()> {
    env_logger::init();
    let rt = tokio::runtime::Runtime::new().context("impossibile creare il runtime Tokio")?;
    let ui = MainWindow::new().context("impossibile creare la finestra Slint")?;
    let mut app = App::new(rt.handle().clone(), ui);
    app.bind_ui(&app.ui);
    app.start_server()?;
    app.ui.show();

    // slint 1.9.2: MainWindowHandle non e' Send, quindi i comandi UI prodotti
    // dai worker tokio viaggiano su un canale e vengono applicati qui, sul
    // thread UI, tramite un timer periodico.
    // La closure cattura `app` (che possiede la UI) per chiamare i setter
    // direttamente sull'handle dentro la closure.
    let ui_timer = slint::Timer::default();
    ui_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(100),
        move || {
            while let Ok(cmd) = app.ui_rx.try_recv() {
                match cmd {
                    UiCommand::StatusText(s) => app.ui.set_status_text(s.into()),
                    UiCommand::ChatText(s) => app.ui.set_chat_text(s.into()),
                    UiCommand::SasText(s) => app.ui.set_sas_text(s.into()),
                    UiCommand::PairingVisible(b) => app.ui.set_pairing_visible(b),
                    UiCommand::PhoneConnected(b) => app.ui.set_phone_connected(b),
                    UiCommand::PhoneMetrics(s) => app.ui.set_phone_metrics(s.into()),
                    UiCommand::Log(s) => app.ui.set_log_text(s.into()),
                }
            }
        },
    );

    slint::run_event_loop().context("event loop Slint terminato con errore")?;
    Ok(())
}
