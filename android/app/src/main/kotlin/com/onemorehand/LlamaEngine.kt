package com.onemorehand

/**
 * Binding JNI al motore di calcolo del telefono (libllama compilato con l'NDK).
 *
 * La parte nativa (JNI C++ su libllama.so) viene implementata nello stadio 4 con
 * cargo-ndk/ndk-build. Questa classe è il binding completo: i metodi `external`
 * sono reali e `System.loadLibrary("omh_llama")` carica la libreria nativa
 * quando presente; altrimenti l'app segnala graziosamente che il motore
 * telefonico non è ancora disponibile (vedi MainActivity).
 */
class LlamaEngine {
    private var loaded = false

    init {
        try {
            System.loadLibrary("omh_llama")
            loaded = true
        } catch (e: UnsatisfiedLinkError) {
            // libreria nativa assente: verrà fornita nello stadio 4 (NDK)
            loaded = false
        }
    }

    /** Inizializza il contesto di inferenza con un modello GGUF. Restituisce il handle del contesto (0 se fallito). */
    external fun llamaInit(modelPath: String): Long

    /** Esegue l'inferenza su `prompt`. Restituisce il testo generato. */
    external fun llamaGenerate(ctx: Long, prompt: String, nPredict: Int, temperature: Float): String

    /** Libera il contesto. */
    external fun llamaFree(ctx: Long)

    /** Token al secondo misurati dall'ultima inferenza. */
    external fun llamaTokensPerSecond(): Double

    fun isAvailable(): Boolean = loaded
}
