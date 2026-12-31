// Genera il file di stile predefinito atteso dalla macro inline `slint::slint!`
// (slint-build non e' usato: il suo backend crashava su alcuni ambienti Windows).
// I widget dell'UI definiscono gia' tutti i colori esplicitamente, quindi uno
// stile vuoto e' sufficiente. Slint cerca il file in posizioni diverse a seconda
// della versione, quindi lo scriviamo sia in OUT_DIR che nella cartella build
// del crate.
fn main() {
    let out = std::env::var("OUT_DIR").expect("OUT_DIR non definito");
    let out_path = std::path::Path::new(&out);
    let contents = b"fluent";
    let build_dir = out_path
        .parent()
        .and_then(|p| p.parent())
        .expect("percorso OUT_DIR Slint non valido");
    std::fs::create_dir_all(build_dir.join("omh-pc"))
        .expect("impossibile creare cartella build/omh-pc");
    std::fs::write(out_path.join("SLINT_DEFAULT_STYLE.txt"), contents)
        .expect("impossibile scrivere SLINT_DEFAULT_STYLE.txt in OUT_DIR");
    std::fs::write(build_dir.join("SLINT_DEFAULT_STYLE.txt"), contents)
        .expect("impossibile scrivere SLINT_DEFAULT_STYLE.txt nella cartella build");
    std::fs::write(
        build_dir.join("omh-pc").join("SLINT_DEFAULT_STYLE.txt"),
        contents,
    )
    .expect("impossibile scrivere SLINT_DEFAULT_STYLE.txt in build/omh-pc");
}
