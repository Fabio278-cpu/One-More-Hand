// Binding JNI nativo per il motore di calcolo del telefono (lib llama.cpp compilato con l'NDK).
//
// Questo file viene compilato dallo script di CI (stadio 4) con l'Android NDK
// e linkato contro llama.cpp (https://github.com/ggerganov/llama.cpp).
// Non è stato compilato né testato localmente (nessun NDK disponibile in questo
// ambiente): va verificato nel CI prima di essere dichiarato funzionante.
// Firma JNI: package com.onemorehand, classe LlamaEngine.

#include <jni.h>
#include <limits.h>
#include <stdint.h>
#include <string.h>
#include <time.h>
#include <stdlib.h>
#include <pthread.h>

#include <llama.h>

// Stato nativo semplificato (v1: un unico contesto di inferenza alla volta).
// Protetto da g_lock per evitare use-after-free / double-free su chiamate
// concorrenti di llamaInit / llamaGenerate / llamaFree da thread diversi.
static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static struct llama_model *g_model = NULL;
static struct llama_context *g_ctx = NULL;
static int g_backend_initialized = 0;
static double g_tok_per_sec = 0.0;

static void lock(void) { pthread_mutex_lock(&g_lock); }
static void unlock(void) { pthread_mutex_unlock(&g_lock); }

// Libera modello e contesto. Deve essere chiamata con g_lock già detenuto.
static void release_context_locked(void) {
    if (g_ctx != NULL) {
        llama_free(g_ctx);
        g_ctx = NULL;
    }
    if (g_model != NULL) {
        llama_model_free(g_model);
        g_model = NULL;
    }
    g_tok_per_sec = 0.0;
}

// Decodifica una stringa UTF-8 (`src`, `src_len` byte) in UTF-16 (`jchar`).
// Alloca un buffer di destinazione (chiamante deve free()arlo).
// Restituisce il numero di jchar scritti, o -1 su errore di allocazione.
// Gestisce i surrogate pair per code point > U+FFFF.
static jsize utf8_to_jchar(const char *src, int src_len, jchar **out) {
    int cap = src_len > 0 ? src_len : 1;
    jchar *buf = (jchar *)malloc((size_t)cap * sizeof(jchar));
    if (buf == NULL) return -1;
    int out_len = 0;
    int i = 0;
    while (i < src_len) {
        unsigned char c = (unsigned char)src[i];
        uint32_t cp;
        int seq;
        if (c < 0x80) {
            cp = c; seq = 1;
        } else if ((c & 0xE0) == 0xC0 && i + 1 < src_len) {
            cp = (c & 0x1F) << 6 | ((unsigned char)src[i + 1] & 0x3F);
            seq = 2;
        } else if ((c & 0xF0) == 0xE0 && i + 2 < src_len) {
            cp = (c & 0x0F) << 12 | ((unsigned char)src[i + 1] & 0x3F) << 6 |
                 ((unsigned char)src[i + 2] & 0x3F);
            seq = 3;
        } else if ((c & 0xF8) == 0xF0 && i + 3 < src_len) {
            cp = (c & 0x07) << 18 | ((unsigned char)src[i + 1] & 0x3F) << 12 |
                 ((unsigned char)src[i + 2] & 0x3F) << 6 | ((unsigned char)src[i + 3] & 0x3F);
            seq = 4;
        } else {
            // byte di continuazione isolato o sequenza invalida: sostituisce con U+FFFD
            cp = 0xFFFD; seq = 1;
        }
        if (cp > 0xFFFF) {
            // surrogate pair
            cp -= 0x10000;
            if (out_len + 2 > cap) {
                cap = out_len + 4;
                jchar *tmp = (jchar *)realloc(buf, (size_t)cap * sizeof(jchar));
                if (tmp == NULL) { free(buf); return -1; }
                buf = tmp;
            }
            buf[out_len++] = (jchar)(0xD800 | (cp >> 10));
            buf[out_len++] = (jchar)(0xDC00 | (cp & 0x3FF));
        } else {
            if (out_len + 1 > cap) {
                cap = out_len + 2;
                jchar *tmp = (jchar *)realloc(buf, (size_t)cap * sizeof(jchar));
                if (tmp == NULL) { free(buf); return -1; }
                buf = tmp;
            }
            buf[out_len++] = (jchar)cp;
        }
        i += seq;
    }
    *out = buf;
    return (jsize)out_len;
}

// Java: external fun llamaInit(modelPath: String): Long
JNIEXPORT jlong JNICALL
Java_com_onemorehand_LlamaEngine_llamaInit(JNIEnv *env, jobject thiz, jstring modelPath) {
    const char *path = (*env)->GetStringUTFChars(env, modelPath, NULL);
    if (path == NULL) return 0;

    lock();
    release_context_locked();
    if (!g_backend_initialized) {
        llama_backend_init();
        g_backend_initialized = 1;
    }

    struct llama_model_params model_params = llama_model_default_params();
    struct llama_context_params ctx_params = llama_context_default_params();
    ctx_params.n_ctx = 2048;
    ctx_params.n_batch = 2048;

    g_model = llama_model_load_from_file(path, model_params);
    (*env)->ReleaseStringUTFChars(env, modelPath, path);

    if (g_model == NULL) {
        unlock();
        return 0;
    }

    g_ctx = llama_init_from_model(g_model, ctx_params);
    if (g_ctx == NULL) {
        llama_model_free(g_model);
        g_model = NULL;
        unlock();
        return 0;
    }

    unlock();
    return (jlong)(intptr_t)g_ctx;
}

// Java: external fun llamaGenerate(ctx: Long, prompt: String, nPredict: Int, temperature: Float): String
JNIEXPORT jstring JNICALL
Java_com_onemorehand_LlamaEngine_llamaGenerate(JNIEnv *env, jobject thiz, jlong ctxHandle,
                                               jstring prompt, jint nPredict, jfloat temperature) {
    if (nPredict <= 0 || prompt == NULL) {
        return (*env)->NewStringUTF(env, "");
    }

    lock();
    if (g_ctx == NULL || (struct llama_context *)(intptr_t)ctxHandle != g_ctx) {
        unlock();
        return (*env)->NewStringUTF(env, "");
    }

    const char *promptStr = (*env)->GetStringUTFChars(env, prompt, NULL);
    if (promptStr == NULL) {
        unlock();
        return (*env)->NewStringUTF(env, "");
    }

    // Tokenizza il prompt (con BOS, come usano la maggior parte dei modelli GGUF).
    const struct llama_vocab *vocab = llama_model_get_vocab(g_model);
    int32_t prompt_len = (*env)->GetStringUTFLength(env, prompt);
    int32_t n_prompt = llama_tokenize(vocab, promptStr, prompt_len, NULL, 0, true, false);
    if (n_prompt == INT32_MIN) {
        (*env)->ReleaseStringUTFChars(env, prompt, promptStr);
        unlock();
        return (*env)->NewStringUTF(env, "");
    }
    if (n_prompt < 0) n_prompt = -n_prompt;
    llama_token prompt_tokens[2048];
    if (n_prompt <= 0 || n_prompt > (int32_t)(sizeof(prompt_tokens) / sizeof(prompt_tokens[0]))) {
        (*env)->ReleaseStringUTFChars(env, prompt, promptStr);
        unlock();
        return (*env)->NewStringUTF(env, "");
    }
    n_prompt = llama_tokenize(vocab, promptStr, prompt_len, prompt_tokens, n_prompt, true, false);
    (*env)->ReleaseStringUTFChars(env, prompt, promptStr);
    if (n_prompt <= 0) {
        unlock();
        return (*env)->NewStringUTF(env, "");
    }
    int max_predict = nPredict;
    if (max_predict > 2048 - n_prompt) max_predict = 2048 - n_prompt;
    if (max_predict <= 0) {
        unlock();
        return (*env)->NewStringUTF(env, "");
    }

    llama_memory_clear(llama_get_memory(g_ctx), true);
    struct llama_batch batch = llama_batch_get_one(prompt_tokens, n_prompt);

    clock_t t0 = clock();

    // Decodifica il prompt.
    if (llama_decode(g_ctx, batch) != 0) {
        unlock();
        return (*env)->NewStringUTF(env, "");
    }

    struct llama_sampler *sampler = llama_sampler_chain_init(llama_sampler_chain_default_params());
    struct llama_sampler *temp_sampler = llama_sampler_init_temp(temperature);
    struct llama_sampler *dist_sampler = llama_sampler_init_dist(LLAMA_DEFAULT_SEED);
    if (sampler == NULL || temp_sampler == NULL || dist_sampler == NULL) {
        if (sampler != NULL) llama_sampler_free(sampler);
        if (temp_sampler != NULL) llama_sampler_free(temp_sampler);
        if (dist_sampler != NULL) llama_sampler_free(dist_sampler);
        unlock();
        return (*env)->NewStringUTF(env, "");
    }
    llama_sampler_chain_add(sampler, temp_sampler);
    llama_sampler_chain_add(sampler, dist_sampler);

    // Generazione token per token.
    jsize cap = (jsize)(max_predict + 16);
    jchar *out = (jchar *)malloc((size_t)cap * sizeof(jchar));
    jsize out_len = 0;
    int alloc_failed = 0;

    if (out == NULL) {
        llama_sampler_free(sampler);
        unlock();
        return (*env)->NewStringUTF(env, "");
    }

    int n_generated = 0;
    for (int i = 0; i < max_predict; i++) {
        llama_token tok = llama_sampler_sample(sampler, g_ctx, -1);
        if (tok == LLAMA_TOKEN_NULL || llama_vocab_is_eog(vocab, tok)) break;
        const char *text = llama_vocab_get_text(vocab, tok);
        if (text == NULL) break;

        // Decodifica UTF-8 -> UTF-16 e accumula nel buffer di output.
        jchar *decoded = NULL;
        jsize dec_len = utf8_to_jchar(text, (int)strlen(text), &decoded);
        if (dec_len < 0) { alloc_failed = 1; break; }
        while (out_len + dec_len > cap) {
            cap *= 2;
            jchar *tmp = (jchar *)realloc(out, (size_t)cap * sizeof(jchar));
            if (tmp == NULL) { free(decoded); alloc_failed = 1; break; }
            out = tmp;
        }
        if (alloc_failed) { free(decoded); break; }
        memcpy(out + out_len, decoded, (size_t)dec_len * sizeof(jchar));
        out_len += dec_len;
        free(decoded);
        n_generated++;

        if (i + 1 < max_predict) {
            batch = llama_batch_get_one(&tok, 1);
            if (llama_decode(g_ctx, batch) != 0) break;
        }
    }

    clock_t t1 = clock();
    double elapsed = (double)(t1 - t0) / CLOCKS_PER_SEC;
    if (elapsed > 0.0 && n_generated > 0) {
        g_tok_per_sec = (double)n_generated / elapsed;
    }

    jstring result = (*env)->NewString(env, out, out_len);
    free(out);
    llama_sampler_free(sampler);
    unlock();
    return result;
}

// Java: external fun llamaFree(ctx: Long)
JNIEXPORT void JNICALL
Java_com_onemorehand_LlamaEngine_llamaFree(JNIEnv *env, jobject thiz, jlong ctxHandle) {
    (void)env; (void)thiz; (void)ctxHandle;
    lock();
    release_context_locked();
    unlock();
}

// Java: external fun llamaTokensPerSecond(): Double
JNIEXPORT jdouble JNICALL
Java_com_onemorehand_LlamaEngine_llamaTokensPerSecond(JNIEnv *env, jobject thiz) {
    (void)env; (void)thiz;
    lock();
    double v = g_tok_per_sec;
    unlock();
    return v;
}
