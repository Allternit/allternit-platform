package com.allternit.tinyasr;

/**
 * A loaded language pack. Sessions keep it in memory by themselves, so it may be closed before them.
 * Every call may come from any thread, blocks while it works, and may throw {@link TinyAsrException}.
 */
public final class TinyAsrModels implements AutoCloseable {
    private long handle;

    /**
     * @param asrPath an uncompressed .tzf pack
     * @param vadPath TinyASR's own silero_vad.onnx
     * @param threads 1 to 8; 2 suits phones
     */
    public TinyAsrModels(String asrPath, String vadPath, int threads) {
        handle = Native.modelsLoad(asrPath, vadPath, threads);
    }

    /** The pack's language codes, as a JSON array of strings. */
    public synchronized String languages() {
        return Native.modelsLanguages(Native.open(handle));
    }

    /**
     * Live audio, for dictation and conversation.
     *
     * @param lang one language code of the pack
     * @param beam 0 for the default (4); 1 is fastest
     * @param lowCpu true on slow phones
     */
    public synchronized TinyAsrSession newSession(String lang, int beam, boolean lowCpu) {
        return new TinyAsrSession(Native.sessionNew(Native.open(handle), lang, beam, lowCpu));
    }

    /** A finished recording (mono, 16 kHz, -1 to 1): its words, as a JSON array. Other calls here wait for it. */
    public synchronized String transcribe(String lang, int beam, float[] pcm, int offset, int length) {
        return Native.transcribe(Native.open(handle), lang, beam, pcm, offset, length);
    }

    @Override
    public synchronized void close() {
        Native.modelsFree(handle);
        handle = 0;
    }
}
