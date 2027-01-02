package com.allternit.tinyasr;

/** The native methods (services/voice/tinyasr-ffi/src/jni.rs). Only the classes here call them: they own the handles. */
final class Native {
    static {
        System.loadLibrary("tinyasr_ffi");
    }

    private Native() {}

    static native long modelsLoad(String asrPath, String vadPath, int threads);

    static native void modelsFree(long models);

    static native String modelsLanguages(long models);

    static native String transcribe(long models, String lang, int beam, float[] pcm, int offset, int length);

    static native long sessionNew(long models, String lang, int beam, boolean lowCpu);

    static native String sessionPush(long session, float[] pcm, int offset, int length);

    static native String sessionFinish(long session);

    static native void sessionFree(long session);

    static native long vadNew(String vadPath);

    static native float vadStep(long vad, float[] pcm, int offset);

    static native void vadReset(long vad);

    static native void vadFree(long vad);

    static long open(long handle) {
        if (handle == 0) throw new IllegalStateException("already closed");
        return handle;
    }
}
