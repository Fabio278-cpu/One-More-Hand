// Binding JNI nativo per il motore di calcolo del telefono (lib llama.cpp compilato con l'NDK).
//
// Questo file viene compilato dallo script di CI (stadio 4) con l'Android NDK
// e linkato contro llama.cpp (https://github.com/ggerganov/llama.cpp).
// Non è stato compilato né testato localmente (nessun NDK disponibile in questo
// ambiente): va verificato nel CI prima di essere dichiarato funzionante.
// Firma JNI: package com.onemorehand, classe LlamaEngine.

#include <jni.h>
#include <string.h>
#include <time.h>

#include <llama.h>

// Stato nativo semplificato (v1: un unico contesto di inferenza alla volta).
static struct llama_model *g_model = NULL;
static struct llama_context *g_ctx = NULL;
static double g_tok_per_sec = 0.0;

static void release_context(void) {
    if (g_ctx != NULL) {
        llama_free(g_ctx);
        g_ctx = NULL;
    }
    if (g_model != NULL) {
        llama_free_model(g_model);
        g_model = NULL;
    }
    g_tok_per_sec = 0.0;
}

// Java: external fun llamaInit(modelPath: String): Long
JNIEXPORT jlong JNICALL
Java_com_onemorehand_LlamaEngine_llamaInit(JNIEnv *env, jobject thiz, jstring modelPath) {
    const char *path = (*env)->GetStringUTFChars(env, modelPath, NULL);
    if (path == NULL) return 0;

    release_context();

    struct llama_model_params model_params = llama_model_default_params();
    struct llama_context_params ctx_params = llama_context_default_params();
    ctx_params.n_ctx = 2048;
    ctx_params.seed = -1;

    g_model = llama_load_model_from_file(path, model_params);
    (*env)->ReleaseStringUTFChars(env, modelPath, path);

    if (g_model == NULL) {
        return 0;
    }

    g_ctx = llama_new_context_with_model(g_model, ctx_params);
    if (g_ctx == NULL) {
        llama_free_model(g_model);
        g_model = NULL;
        return 0;
    }

    return (jlong)(intptr_t)g_ctx;
}

// Java: external fun llamaGenerate(ctx: Long, prompt: String, nPredict: Int, temperature: Float): String
JNIEXPORT jstring JNICALL
Java_com_onemorehand_LlamaEngine_llamaGenerate(JNIEnv *env, jobject thiz, jlong ctxHandle,
                                               jstring prompt, jint nPredict, jfloat temperature) {
    if (g_ctx == NULL || nPredict <= 0) {
        return (*env)->NewStringUTF(env, "");
    }

    const char *promptStr = (*env)->GetStringUTFChars(env, prompt, NULL);
    if (promptStr == NULL) {
        return (*env)->NewStringUTF(env, "");
    }

    // Tokenizza il prompt (con BOS, come usano la maggior parte dei modelli GGUF).
    llama_token prompt_tokens[2048];
    int n_prompt = llama_tokenize(g_ctx, promptStr, prompt_tokens, 2048, true);
    (*env)->ReleaseStringUTFChars(env, prompt, promptStr);
    if (n_prompt <= 0) {
        return (*env)->NewStringUTF(env, "");
    }

    // Batch per il prompt.
    struct llama_batch batch = llama_batch_init(n_prompt > 0 ? n_prompt : 1, 0, 1);
    for (int i = 0; i < n_prompt; i++) {
        llama_batch_add(&batch, prompt_tokens[i], i, NULL, 0);
    }

    clock_t t0 = clock();

    // Decodifica il prompt.
    if (llama_decode(g_ctx, batch, 0) != 0) {
        llama_batch_free(batch);
        return (*env)->NewStringUTF(env, "");
    }

    // Generazione token per token.
    jsize cap = (jsize)(nPredict + 16);
    jchar *out = (jchar *)malloc(cap * sizeof(jchar));
    jsize out_len = 0;

    int n_generated = 0;
    for (int i = 0; i < nPredict; i++) {
        llama_token tok = llama_sample_token(g_ctx, &batch, n_prompt + i - 1, 0);
        const char *text = llama_token_get_text(g_ctx, tok);
        if (text == NULL) break;

        // Aggiunge il token al batch per il passo successivo.
        llama_batch_clear(&batch);
        llama_batch_add(&batch, tok, n_prompt + i, NULL, 0);

        if (llama_decode(g_ctx, batch, 0) != 0) break;

        // Accumula il testo generato (UTF-8 -> UTF-16 per Java).
        int need = (int)strlen(text);
        while (out_len + need > cap) {
            cap *= 2;
            out = (jchar *)realloc(out, cap * sizeof(jchar));
        }
        for (int k = 0; text[k] != '\0'; k++) {
            out[out_len++] = (jchar)(unsigned char)text[k];
        }
        n_generated++;

        // Stop su token di fine frase (EOS, tipicamente id 2 per molti modelli; ignorato se sconosciuto).
        if (tok == 2) break;
    }

    clock_t t1 = clock();
    double elapsed = (double)(t1 - t0) / CLOCKS_PER_SEC;
    if (elapsed > 0.0 && n_generated > 0) {
        g_tok_per_sec = (double)n_generated / elapsed;
    }

    jstring result = (*env)->NewString(env, out, out_len);
    free(out);
    llama_batch_free(batch);
    return result;
}

// Java: external fun llamaFree(ctx: Long)
JNIEXPORT void JNICALL
Java_com_onemorehand_LlamaEngine_llamaFree(JNIEnv *env, jobject thiz, jlong ctxHandle) {
    (void)env; (void)thiz; (void)ctxHandle;
    release_context();
}

// Java: external fun llamaTokensPerSecond(): Double
JNIEXPORT jdouble JNICALL
Java_com_onemorehand_LlamaEngine_llamaTokensPerSecond(JNIEnv *env, jobject thiz) {
    (void)env; (void)thiz;
    return g_tok_per_sec;
}
