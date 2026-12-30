//! Punto di ingresso dell'applicazione PC.

mod app;
mod discovery;
mod runner;

use anyhow::{Context, Result};
use app::{App, MainWindow};
use slint::ComponentHandle;
use std::sync::Arc;

fn main() -> Result<()> {
    env_logger::init();
    let rt = tokio::runtime::Runtime::new().context("impossibile creare il runtime Tokio")?;
    let ui = MainWindow::new().context("impossibile creare la finestra Slint")?;
    let app = Arc::new(App::new(rt.handle().clone(), ui.as_weak()));
    app.bind_ui(&ui);
    app.start_server()?;
    let _ = ui.show();
    slint::run_event_loop().context("event loop Slint terminato con errore")?;
    Ok(())
}
