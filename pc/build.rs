// Genera il file di stile predefinito atteso dalla macro inline `slint::slint!`
// (slint-build non e' usato: il suo backend crashava su alcuni ambienti Windows).
// I widget dell'UI definiscono gia' tutti i colori esplicitamente, quindi uno
// stile vuoto e' sufficiente. Slint cerca il file in posizioni diverse a seconda
// della versione, quindi lo scriviamo sia in OUT_DIR che nella cartella build
// del crate.
fn main() {
    let out = std::env::var("OUT_DIR").expect("OUT_DIR non definito");
    let out_path = std::path::Path::new(&out);
    let target = std::env::var("TARGET").unwrap_or_default();
    let contents = if target.contains("windows") { b"native".as_slice() } else { b"fluent".as_slice() };
    let build_dir = out_path
        .parent()
        .and_then(|p| p.parent())
        .expect("percorso OUT_DIR Slint non valido");
    std::fs::write(build_dir.join("SLINT_DEFAULT_STYLE.txt"), contents)
        .expect("impossibile scrivere SLINT_DEFAULT_STYLE.txt nella cartella build");
}
