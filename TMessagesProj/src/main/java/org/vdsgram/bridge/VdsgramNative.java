package org.vdsgram.bridge;

/**
 * The native library of VDSgram ({@code libvdsgram.so}).
 *
 * <p>The library keeps one session per handle. A session owns a worker thread that talks to Telegram, so
 * none of the calls here waits for the network: they are safe to make from the main thread, with the
 * exception of {@link #poll(long, int)}, which waits for a change for at most {@code timeoutMs}
 * milliseconds.
 *
 * <p>Everything crosses the boundary as JSON, in the protocol of {@code vdsgram-ui}:
 * <ul>
 *   <li>{@link #action(long, String)} sends an action of the user, for example
 *       {@code {"type":"open_chat","peer":"u7"}};
 *   <li>{@link #view(long)} returns the screen as a tree of nodes: columns, rows, texts, buttons,
 *       inputs and so on, each with its style;
 *   <li>{@link #poll(long, int)} returns {@code {"revision":N,"events":[...]}}, where the revision
 *       grows every time the screen changes and the events are what the client did (a message
 *       arrived, the connection went down, ...).
 * </ul>
 *
 * <p>An unknown handle or malformed input gives {@code 0}, {@code false} or {@code null}; no call
 * throws because of the native side.
 */
public final class VdsgramNative {
    static {
        System.loadLibrary("vdsgram");
    }

    private VdsgramNative() {
    }

    /**
     * Starts a session.
     *
     * @param configJson the credentials and settings, for example
     *                   {@code {"api_id":12345,"api_hash":"...","data_dir":"/data/user/0/.../files"}}
     * @return the handle of the session, or 0 when the configuration is not usable
     */
    private static native long nativeOpen(String configJson);
    public static long open(String configJson) { return nativeOpen(configJson); }

    /**
     * Posts an action of the user.
     *
     * @return whether the action was queued
     */
    private static native boolean nativeAction(long handle, String actionJson);
    public static boolean action(long handle, String actionJson) { return nativeAction(handle, actionJson); }

    /**
     * The current screen, as JSON.
     *
     * @return the view tree, or null for an unknown handle
     */
    private static native String nativeView(long handle);
    public static String view(long handle) { return nativeView(handle); }

    /**
     * Waits for a change of the screen or for an event.
     *
     * @param timeoutMs how long to wait, in milliseconds
     * @return {@code {"revision":N,"events":[...]}}, or null for an unknown handle
     */
    private static native String nativePoll(long handle, int timeoutMs);
    public static String poll(long handle, int timeoutMs) { return nativePoll(handle, timeoutMs); }

    /**
     * Stops a session and frees its resources. The handle is not valid afterwards.
     */
    private static native void nativeClose(long handle);
    public static void close(long handle) { nativeClose(handle); }
}
