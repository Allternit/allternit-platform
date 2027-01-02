package com.allternit.tinyasr;

/**
 * One live recognition, from {@link TinyAsrModels#newSession}. Results are JSON arrays of events ("[]": nothing
 * changed); tinyasr_ffi.h describes them. Calls may come from any thread and run one at a time; close() waits for a
 * running one. Keep them off the main thread.
 */
public final class TinyAsrSession implements AutoCloseable {
    private long handle;

    TinyAsrSession(long handle) {
        this.handle = handle;
    }

    /** Feeds length samples of pcm (mono, 16 kHz, -1 to 1) from offset. */
    public synchronized String push(float[] pcm, int offset, int length) {
        return Native.sessionPush(Native.open(handle), pcm, offset, length);
    }

    /** End of audio: the last words. Only close() may follow. */
    public synchronized String finish() {
        return Native.sessionFinish(Native.open(handle));
    }

    @Override
    public synchronized void close() {
        Native.sessionFree(handle);
        handle = 0;
    }
}
