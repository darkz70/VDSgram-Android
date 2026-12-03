package org.vdsgram.bridge;

/** Minimal host for the Rust JNI interface. */
public final class VdsgramNative {
    static { System.loadLibrary("vdsgram"); }
    private VdsgramNative() {}
    public static native long nativeOpen(String config);
    public static native boolean nativeAction(long handle, String action);
    public static native String nativeView(long handle);
    public static native String nativePoll(long handle, int timeoutMs);
    public static native void nativeClose(long handle);
}
