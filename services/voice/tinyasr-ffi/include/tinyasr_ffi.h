/* TinyASR for apps: on-device speech recognition. Built by scripts/build-tinyasr-artifacts.sh.
 *
 * Audio is mono float, 16 kHz, -1 to 1. One recognition uses one language; nothing here guesses it.
 *
 * Results. Functions that can fail return a tasr_status. Output pointers are set to NULL (probabilities to 0) before
 * anything else, so they are safe to read after a failure. err, where there is one, receives the reason as UTF-8,
 * cut to err_len bytes including the NUL; it may be NULL. Panics never leave the library: they become
 * TASR_ERR_INTERNAL.
 *
 * Ownership. Free each handle once, with its own function; freeing NULL does nothing. A session keeps its models
 * alive, so models and sessions may be freed in any order. char * results belong to the caller: free them with
 * tasr_string_free.
 *
 * Threads. Any function may be called from any thread, and calls on one handle at the same time wait for each other.
 * The exception is freeing: no other call may be running on that handle, or start after it. Calls do real work
 * (a push can take tens of milliseconds): keep them off the main thread. */
#ifndef TINYASR_FFI_H
#define TINYASR_FFI_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

typedef struct tasr_models tasr_models;
typedef struct tasr_session tasr_session;
typedef struct tasr_vad tasr_vad;

typedef int32_t tasr_status;
/* (macros, so Swift sees them as Int32, the type of a status) */
#define TASR_OK 0
#define TASR_ERR_NULL 1     /* a required pointer is NULL */
#define TASR_ERR_LENGTH 2   /* an empty model file, a VAD step that is not 512 samples, or over TASR_MAX_SAMPLES */
#define TASR_ERR_ARGUMENT 3 /* NaN or infinite audio, beam over 16, text that is not UTF-8, unaligned audio */
#define TASR_ERR_LOAD 4     /* a model file is missing, damaged or of another version */
#define TASR_ERR_LANGUAGE 5 /* no language, several, or one the pack does not have */
#define TASR_ERR_FINISHED 6 /* push or finish after finish */
#define TASR_ERR_INTERNAL 7 /* a caught panic; after it a session only answers this: free it and start another */

#define TASR_ABI_VERSION 1
#define TASR_SAMPLE_RATE 16000
#define TASR_VAD_SAMPLES 512
#define TASR_MAX_SAMPLES 9600000 /* most samples in one call: 10 minutes */

uint32_t tasr_abi_version(void);              /* TASR_ABI_VERSION of the built library */
const char *tasr_status_message(int32_t status); /* static, English, never NULL */
void tasr_string_free(char *s);

/* Models: an uncompressed .tzf language pack and TinyASR's own silero_vad.onnx. threads: 1 to 8 (0 counts as 1, more
 * than 8 as 8); 2 suits phones. The bytes are copied. Prefer the file version: it never holds the whole pack twice. */
tasr_status tasr_models_load_files(const char *asr_path, const char *vad_path, uint32_t threads,
                                   tasr_models **models_out, char *err, size_t err_len); /* not in the wasm build */
tasr_status tasr_models_load(const uint8_t *asr, size_t asr_len, const uint8_t *vad, size_t vad_len, uint32_t threads,
                             tasr_models **models_out, char *err, size_t err_len);
void tasr_models_free(tasr_models *models);
/* The pack's language codes: ["en","es","it","pt"]. */
tasr_status tasr_models_languages(const tasr_models *models, char **json_out);

/* Live audio, for dictation and conversation. lang: one code of the pack, in any case; a plain code takes the pack's
 * first variant ("uz" is "uz-Latn"). beam: 0 for the default (4), 1 is fastest. low_cpu: not 0 on slow phones.
 *
 * push takes any number of samples, also 0. push and finish return a JSON array of events, "[]" when nothing changed:
 *   {"type":"partial","open":[word...],"tail":[word...]}  not final: open then tail replace the previous partial
 *   {"type":"commit","words":[word...]}                   final: append, never changes again
 *   {"type":"eou","at":3.10,"p":0.930}                    how likely the sentence has ended, at a pause; only from
 *                                                         packs with an end-of-turn head
 *   {"type":"replace","words":[word...]}                  reserved (needs a paragraph model, which is not loaded)
 *   word: {"text":"Hello,","start":0.52,"end":0.90}, in seconds; "join":true when no space goes before it
 * finish ends the audio, returns the last words and releases the session's memory; the handle still needs freeing.
 * To throw a recognition away, just free it. */
tasr_status tasr_session_new(const tasr_models *models, const char *lang, uint32_t beam, int32_t low_cpu,
                             tasr_session **session_out, char *err, size_t err_len);
tasr_status tasr_session_push(const tasr_session *session, const float *pcm, size_t n, char **events_out);
tasr_status tasr_session_finish(const tasr_session *session, char **events_out);
void tasr_session_free(tasr_session *session);

/* A finished recording in one call: a JSON array of words, as above. Half a second of silence is put around the audio
 * inside the call (without it words at the edges can be lost); times are those of pcm. */
tasr_status tasr_transcribe(const tasr_models *models, const char *lang, uint32_t beam, const float *pcm, size_t n,
                            char **words_out, char *err, size_t err_len);

/* Streaming Silero, for turn taking and barge-in; independent of models and sessions. One step takes exactly
 * TASR_VAD_SAMPLES samples (32 ms) and gives the probability of speech, 0 to 1. reset starts a new stream. */
tasr_status tasr_vad_new_file(const char *vad_path, tasr_vad **vad_out, char *err, size_t err_len); /* not in wasm */
tasr_status tasr_vad_new(const uint8_t *vad, size_t vad_len, tasr_vad **vad_out, char *err, size_t err_len);
tasr_status tasr_vad_step(const tasr_vad *vad, const float *pcm, size_t n, float *prob_out);
tasr_status tasr_vad_reset(const tasr_vad *vad);
void tasr_vad_free(tasr_vad *vad);

#ifdef __wasm__
/* Memory for JavaScript to fill, 16-byte aligned; NULL for 0 bytes or when out of memory. n: the same in both. */
uint8_t *tasr_alloc(size_t n);
void tasr_dealloc(uint8_t *p, size_t n);
#endif

#ifdef __cplusplus
}
#endif
#endif
