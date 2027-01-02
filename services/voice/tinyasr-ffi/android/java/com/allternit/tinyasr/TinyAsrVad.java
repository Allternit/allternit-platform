package com.allternit.tinyasr;

/** Streaming Silero, for turn taking and barge-in. Independent of models and sessions. */
public final class TinyAsrVad implements AutoCloseable {
    /** Samples in one step: 32 ms at 16 kHz. */
    public static final int STEP_SAMPLES = 512;

    private long handle;

    /** @param vadPath TinyASR's own silero_vad.onnx */
    public TinyAsrVad(String vadPath) {
        handle = Native.vadNew(vadPath);
    }

    /** The probability of speech, 0 to 1, in the {@link #STEP_SAMPLES} samples of pcm from offset. */
    public synchronized float step(float[] pcm, int offset) {
        return Native.vadStep(Native.open(handle), pcm, offset);
    }

    /** Starts a new stream. */
    public synchronized void reset() {
        Native.vadReset(Native.open(handle));
    }

    @Override
    public synchronized void close() {
        Native.vadFree(handle);
        handle = 0;
    }
}
