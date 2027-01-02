package com.allternit.tinyasr;

/** A failed TinyASR call. {@link #status} is one of the constants (TASR_ERR_* in tinyasr_ffi.h). */
public final class TinyAsrException extends RuntimeException {
    private static final long serialVersionUID = 1L;

    public static final int NULL_ARGUMENT = 1;
    /** The offset and length do not fit the array, or are more than 10 minutes of audio. */
    public static final int BAD_LENGTH = 2;
    /** NaN or infinite audio, or a beam over 16. */
    public static final int BAD_ARGUMENT = 3;
    /** A model file is missing, damaged or of another version. */
    public static final int LOAD_FAILED = 4;
    /** No language, several, or one the pack does not have. */
    public static final int BAD_LANGUAGE = 5;
    /** push or finish after finish. */
    public static final int FINISHED = 6;
    /** A caught internal error. A session that threw it is spent: close it and start another. */
    public static final int INTERNAL = 7;

    public final int status;

    TinyAsrException(int status, String message) {
        super(message);
        this.status = status;
    }
}
