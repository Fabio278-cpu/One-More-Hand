# One More Hand

One Android phone as an AI accelerator for a low-end PC.

The PC (Windows/Linux) is the hub: UI, files, models, scheduler. The Android phone is only the compute engine. The link is mandatory USB-C (USB tethering or ADB reverse); Wi-Fi is an optional second channel. Works offline after model download.

## Repository layout

```
one-more-hand/
├── core/              # Shared core (Rust): protocol, transport, crypto, metrics, models, scheduler
├── pc/                # PC UI (Slint + Rust), TCP server, local llama.cpp runner
├── android/           # Phone app (Kotlin, minSdk 28, targetSdk 34)
├── README.md          # This file (English)
├── README.it.md       # Italian version
└── LICENSE            # MIT
```

Method: one stage at a time — (1) architecture, (2) PC + Android over USB, (3) pairing and encryption, (4) AI chat and metrics, (5) other modes, (6) Wi-Fi and Bluetooth, (7) publishing. For each stage: complete files, tests and build commands. No placeholder code: nothing is declared working unless tested.

## Security

- Ephemeral X25519 handshake, 6-digit SAS (`SHA-256` over `shared || pkOurs || pkTheirs || "OneMoreHand-SAS-v1"`) compared by the user to prevent MITM.
- Commitment `SHA-256(SAS || "omh-commit")` before the exchange; confirmation `SHA-256(SAS || "omh-confirm")`.
- AES-256-GCM channel with nonce `[seq u32 LE][fixed 8 bytes]` and keys derived via HKDF-SHA256 (`salt = pkOurs || pkTheirs`, `info = "omh-channel-v1"`). Channel activates only after `PairResult ok = true`.
- llama.cpp with quantized GGUF models; CPU on the phone (GPU when convenient).
- No keys or passwords hardcoded in the repository.

## Novita' nella versione 0.0.2

- Interfaccia PC riscritta in Slint: tema scuro, card, accenti ciano, barra di stato e controlli di pairing e motore dell'IA. La UI e' definita con la macro inline `slint::slint!` per evitare lo script di build `slint-build` (crash su alcuni ambienti Windows).
- APK Android corretto: `packageId com.fabio278cpu.onemorehand`, `versionCode 2`, `versionName "0.0.2"`, icone launcher in 4 densita' (`mipmap-mdpi`, `hdpi`, `xhdpi`, `xxhdpi`); ora installabile su Android.

## Novita' nella versione 0.0.4

- **Fix definitivo installazione APK Android**: l'APK prodotto da CI era **non firmato** (`assembleRelease` senza `signingConfig`), quindi l'installazione falliva con `App non installata perche' il pacchetto non risulta valido`. Ora `android/app/build.gradle` firma la release con `signingConfigs.release` e il workflow di CI decodifica il keystore dai segreti di GitHub prima di compilare. L'APK e' installabile e aggiornabile su apparecchi con una versione precedente installata.
- `versionCode 4`, `versionName "0.0.4"`.
- Aggiunto `android/app/proguard-rules.pro` (referenziato da `build.gradle`).
- Chiave di firma: il keystore **non è nel repository**. Va generato una volta (fuori dal repo) e caricato come segreto GitHub `ANDROID_RELEASE_KEYSTORE` in base64, con `ANDROID_RELEASE_STORE_PASSWORD`, `ANDROID_RELEASE_KEY_ALIAS` e `ANDROID_RELEASE_KEY_PASSWORD`. Senza quella chiave non si possono pubblicare aggiornamenti installabili sopra installazioni esistenti: va custodita con cura.
- Installazione: se sul telefono e' già installata una versione firmata con una chiave diversa, disinstallarla prima di installare la nuova.

## Build requirements

- **core (Rust)**: `cargo` 1.80+. On Windows the default target is MSVC and needs the Visual C++ linker (`link.exe`).
- **pc (Slint)**: requires the MSVC C++ toolchain (not compilable locally without Visual Studio Build Tools; builds run on CI).
- **android**: Android SDK, `compileSdk 34`, `minSdk 28`, `targetSdk 34`. No SDK/ADB needed to read the code; APK compilation runs on CI.

## Build and test commands (PC)

From `omh-src`:

```bash
# Build and test the shared core
cargo test -p omh-core

# Release build of the core
cargo build --release -p omh-core

# PC (requires MSVC; run on CI with windows-latest):
cargo test --workspace
cargo build --release -p omh-pc
```

llama.cpp is not bundled: point the PC app at an already-built `llama-cli` and a quantized GGUF model.

## Delivery folders

As requested, the work is organized in two recognizable folders:
- `omh-src/` — all work **uncompiled** (sources and tests).
- `omh-build/` — all work **plus the necessary compilation** (sources plus locally produced build artifacts; PC Slint UI and Android APK compile on CI).

## Stages

1. Architecture (wire protocol, messages, encryption, scheduler, metrics).
2. PC + Android over USB (TCP, frame `[u32 BE length][protobuf payload]`, max 16 MiB).
3. Pairing and encryption (X25519 handshake, SAS, AES-256-GCM channel).
4. AI chat and metrics (local llama.cpp on PC, phone RAM/CPU/battery/temperature/link metrics).
5. Other modes (PhoneOnly, SharedRpc, SplitTasks; PcOnly fallback).
6. Wi-Fi and Bluetooth (second channel / commands and status).
7. Publishing (GitHub Actions, Releases with SHA-256, no keys in repo).

## Release

Quando si è pronti per una pubblicazione, creare e pushare un tag annotato:

```bash
git tag -a v0.0.4 -m "Release v0.0.4"
git push origin v0.0.4
```

For signed Android releases, configure the GitHub Actions repository secrets `ANDROID_RELEASE_KEYSTORE` (base64-encoded keystore), `ANDROID_RELEASE_KEYSTORE_PASSWORD`, `ANDROID_RELEASE_KEY_ALIAS`, and `ANDROID_RELEASE_KEY_PASSWORD`. Keep the keystore and passwords private and backed up; using a different signing key prevents Android from installing future updates over this app.

Il push del tag avvia il workflow CI (`ci.yml`) che:
1. Testa e linta `omh-core` su Ubuntu.
2. Compila `omh-pc` in release su Windows (MSVC) e carica `omh-pc.exe`.
3. Compila e verifica la firma dell'APK Android release con JNI/NDK e llama.cpp (pin `b10058`).
4. Calcola SHA-256 di tutti gli artefatti.
5. Crea la GitHub Release e carica artefatti + file `.sha256`.

Non commitare mai chiavi, password o segreti nel repository.

## License

MIT. See `LICENSE`.
