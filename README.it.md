# One More Hand

Un telefono Android usato come acceleratore AI per un PC poco potente.

Il PC (Windows/Linux) è il centro: interfaccia, file, modelli e scheduler. Il telefono Android è solo il motore di calcolo. Il collegamento è obbligatoriamente USB-C (USB tethering o inoltro ADB); il Wi-Fi è un secondo canale opzionale. Funziona senza internet dopo il download dei modelli.

## Struttura del repository

```
one-more-hand/
├── core/              # Nucleo condiviso (Rust): protocollo, trasporto, cifratura, misure, modelli, scheduler
├── pc/                # Interfaccia PC (Slint + Rust), server TCP, runner llama.cpp locale
├── android/           # App telefono (Kotlin, minSdk 28, targetSdk 34)
├── README.md          # Questo file (inglese)
├── README.it.md       # Versione italiana
└── LICENSE            # MIT
```

Metodo di lavoro: una tappa alla volta — (1) architettura, (2) PC + Android via USB, (3) abbinamento e cifratura, (4) chat AI e misure, (5) altre modalità, (6) Wi-Fi e Bluetooth, (7) pubblicazione. Per ogni tappa: file completi, test e comandi di compilazione. Niente codice segnaposto: non si dichiara funzionante ciò che non è stato testato.

## Sicurezza

- Handshake X25519 effimero, SAS a 6 cifre (SHA-256 su `shared || pkOurs || pkTheirs || "OneMoreHand-SAS-v1"`) confrontato dall'utente contro gli attacchi MITM.
- Impegno `SHA-256(SAS || "omh-commit")` prima dello scambio; conferma `SHA-256(SAS || "omh-confirm")`.
- Canale AES-256-GCM con nonce `[seq u32 LE][fixed 8 byte]` e chiavi derivate da HKDF-SHA256 (`salt = pkOurs || pkTheirs`, `info = "omh-channel-v1"`). Il canale si attiva solo dopo `PairResult ok = true`.
- llama.cpp con modelli GGUF quantizzati; sul telefono CPU (GPU se conveniente).
- Nessuna chiave o password è hardcodata nel repository.

## Novita' nella versione 0.0.2

- Interfaccia PC riscritta in Slint: tema scuro, card, accenti ciano, barra di stato e controlli di abbinamento e motore dell'IA. La UI e' definita con la macro inline `slint::slint!` per evitare lo script di build `slint-build` (crash su alcuni ambienti Windows).
- APK Android corretto: `packageId com.fabio278cpu.onemorehand`, `versionCode 2`, `versionName "0.0.2"`, icone launcher in 4 densita' (`mipmap-mdpi`, `hdpi`, `xhdpi`, `xxhdpi`); ora installabile su Android.

## Novita' nella versione 0.0.4

- **Fix definitivo installazione APK Android**: l'APK prodotto da CI era **non firmato** (`assembleRelease` senza `signingConfig`), quindi l'installazione falliva con `App non installata perche' il pacchetto non risulta valido`. Ora `android/app/build.gradle` firma la release con `signingConfigs.release` e il workflow di CI decodifica il keystore dai segreti di GitHub prima di compilare. L'APK e' installabile e aggiornabile su apparecchi con una versione precedente installata.
- `versionCode 4`, `versionName "0.0.4"`.
- Aggiunto `android/app/proguard-rules.pro` (referenziato da `build.gradle`).
- Chiave di firma: il keystore **non è nel repository**. Va generato una volta (fuori dal repo) e caricato come segreto GitHub `ANDROID_RELEASE_KEYSTORE` in base64, con `ANDROID_RELEASE_STORE_PASSWORD`, `ANDROID_RELEASE_KEY_ALIAS` e `ANDROID_RELEASE_KEY_PASSWORD`. Senza quella chiave non si possono pubblicare aggiornamenti installabili sopra installazioni esistenti: va custodita con cura.
- Installazione: se sul telefono e' già installata una versione firmata con una chiave diversa, disinstallarla prima di installare la nuova.

## Requisiti di compilazione

- **core (Rust)**: `cargo` 1.80+. Su Windows il target predefinito è MSVC e richiede il linker di Visual C++ (`link.exe`).
- **pc (Slint)**: richiede il toolchain C++ di MSVC (non compilabile in locale senza Build Tools per Visual Studio; la build avviene su CI).
- **android**: Android SDK con `compileSdk 34`, `minSdk 28`, `targetSdk 34`. Nessun SDK/ADB è necessario per leggere il codice; la compilazione dell'APK avviene su CI.

## Comandi di compilazione e test (PC)

Dalla cartella `omh-src`:

```bash
# Compila ed esegue i test del nucleo condiviso
cargo test -p omh-core

# Build release del core
cargo build --release -p omh-core

# PC (richiede MSVC; su CI con windows-latest):
cargo test --workspace
cargo build --release -p omh-pc
```

llama.cpp non è incluso: il percorso di `llama-cli` (già compilato da llama.cpp) e il modello GGUF quantizzato vanno indicati nelle impostazioni dell'app PC.

## Cartelle di consegna

Come richiesto, il lavoro è organizzato in due cartelle riconoscibili:
- `omh-src/` — tutto il lavoro **non compilato** (sorgenti e test).
- `omh-build/` — tutto il lavoro **più la compilazione del necessario** (sorgenti + artefatti di build prodotti localmente; PC Slint e APK Android si compilano in CI).

## Tappe

1. Architettura (definita: protocollo wire, messaggi, cifratura, scheduler, metriche).
2. PC + Android via USB (TCP, frame `[lunghezza u32 BE][payload protobuf]`, max 16 MiB).
3. Abbinamento e cifratura (handshake X25519, SAS, canale AES-256-GCM).
4. Chat AI e misure (llama.cpp locale sul PC, metriche RAM/CPU/batteria/temperatura/collegamento).
5. Altre modalità (PhoneOnly, SharedRpc, SplitTasks; fallback PcOnly).
6. Wi-Fi e Bluetooth (secondo canale / comandi e stato).
7. Pubblicazione (GitHub Actions, Release con SHA-256, nessuna chiave nel repo).

## Rilascio

Quando si è pronti per una pubblicazione, creare e pushare un tag annotato:

```bash
git tag -a v0.0.4 -m "Release v0.0.4"
git push origin v0.0.4
```

Per le release Android firmate, configurare nei GitHub Actions repository secrets `ANDROID_RELEASE_KEYSTORE` (keystore codificato in base64), `ANDROID_RELEASE_KEYSTORE_PASSWORD`, `ANDROID_RELEASE_KEY_ALIAS` e `ANDROID_RELEASE_KEY_PASSWORD`. Conservare keystore e password in modo privato e sicuro: usare una chiave diversa impedisce ad Android di installare gli aggiornamenti futuri sopra questa app.

Il push del tag avvia il workflow CI (`ci.yml`) che:
1. Testa e linta `omh-core` su Ubuntu.
2. Compila `omh-pc` in release su Windows (MSVC) e carica `omh-pc.exe`.
3. Compila e verifica la firma dell'APK Android release con JNI/NDK e llama.cpp (pin `b10058`).
4. Calcola SHA-256 di tutti gli artefatti.
5. Crea la GitHub Release e carica artefatti + file `.sha256`.

Non commitare mai chiavi, password o segreti nel repository.

## Licenza

MIT. Vedi `LICENSE`.
