package org.telegram.tgnet;

/**
 * The grammers network engine of VDSgram.
 *
 * <p>This replaces the native MTProto engine below {@link ConnectionsManager}
 * when the APK is built with it. grammers performs the transport encryption,
 * the authorization-key negotiation and the MTProto framing; this class only
 * moves the client's serialized request bodies to {@code libvdsgram_engine.so}
 * and hands the answers back through the client's existing
 * {@link ConnectionsManager#onRequestComplete} path.
 *
 * <p>Everything the class keeps is a session of the engine inside the app's
 * private storage. It is never shared with the high-level VDSgram client.
 */
public final class VdsgramEngine {
    private static final Object LOCK = new Object();
    private static volatile boolean loaded;
    private static volatile long handle;
    private static int lastToken = 1;

    private VdsgramEngine() {
    }

    /** The answers of the engine; runs on its own thread. */
    public interface RequestCallback {
        void run(int token, int errorCode, byte[] body, String errorText);
    }

    /** Connection changes; values match {@link ConnectionsManager}'s own. */
    public interface StateCallback {
        void run(int state);
    }

    /** `updates` containers as they arrive; runs on the engine's thread. */
    public interface UpdateCallback {
        void run(byte[] body);
    }

    /**
     * True when the APK was built with the Rust engine. Without an opt-in the
     * stock native engine keeps carrying the traffic, so the client stays
     * usable even if the experimental engine fails on a device.
     */
    public static boolean preferred() {
        return load() && nativePreferred();
    }

    /**
     * Loads the engine. Returns {@code false} when the APK has no engine, in
     * which case the caller keeps using the stock native library.
     */
    public static boolean load() {
        if (loaded) return true;
        synchronized (LOCK) {
            if (loaded) return true;
            try {
                System.loadLibrary("vdsgram_engine");
                loaded = true;
            } catch (Throwable error) {
                loaded = false;
            }
            return loaded;
        }
    }

    /**
     * Opens the session of one account. The engine keeps its own database in
     * the account's private storage; the stock engine's database is untouched.
     *
     * @param account  the account slot of the client
     * @param apiId    the application identifier of the APK
     * @param apiHash  the application hash of the APK
     * @param dataDir  the account's private files directory
     * @param stock    the stock engine's database, whose account is reused
     * @param layer    the TL layer this client serializes its objects with
     * @return the session handle, or 0 when the configuration is not usable
     */
    public static long open(int account, int apiId, String apiHash, String dataDir, String stock,
                            int layer, RequestCallback complete, StateCallback state,
                            UpdateCallback update) {
        if (!loaded) return 0;
        synchronized (LOCK) {
            if (handle != 0) return handle;
            handle = nativeOpen(account, apiId, apiHash, dataDir, stock, layer, complete, state, update);
            return handle;
        }
    }

    /**
     * The TL layer of the running engine, as the client handed it over. A
     * client must serialize its objects with this layer when it asks the
     * engine to carry them.
     */
    public static int layer() {
        long session = handle;
        return session == 0 ? 0 : nativeLayer(session);
    }

    /** True when the stored session already has an authorization key. */
    public static boolean hasAuthKey() {
        long session = handle;
        return session != 0 && nativeHasAuthKey(session);
    }

    /**
     * Sends one serialized TL function.
     *
     * @return the request token, or 0 when the engine is not running
     */
    /**
     * The serialized body of a TL function, with a token that the caller has
     * already registered with {@link ConnectionsManager}.
     *
     * @param datacenterId the datacenter the client addressed, or
     *                     {@link ConnectionsManager#DEFAULT_DATACENTER_ID}
     *                     for the account's own one
     */
    public static boolean submit(int token, byte[] body, int datacenterId) {
        long session = handle;
        return session != 0 && body != null && body.length >= 4
                && nativeSend(session, token, body, datacenterId);
    }

    /** Telegram message identifiers of the engine's own clock. */
    public static long nextMessageId() {
        long session = handle;
        return session == 0 ? 0 : nativeMessageId(session);
    }

    public static void cancel(int token) {
        long session = handle;
        if (session != 0) nativeCancel(session, token);
    }

    public static String version() {
        if (!loaded) return "";
        try {
            return nativeVersion();
        } catch (Throwable error) {
            return "";
        }
    }

    public static void close() {
        long session;
        synchronized (LOCK) {
            session = handle;
            handle = 0;
        }
        if (session != 0) nativeClose(session);
    }

    /** Reserves a token before the body is serialized. */
    public static int nextToken() {
        synchronized (LOCK) {
            return lastToken++;
        }
    }

    private static native long nativeOpen(int account, int apiId, String apiHash, String dataDir,
                                          String stock, int layer, RequestCallback complete,
                                          StateCallback state, UpdateCallback update);
    private static native int nativeLayer(long handle);
    private static native boolean nativeHasAuthKey(long handle);
    private static native boolean nativeSend(long handle, int token, byte[] body, int datacenterId);
    private static native void nativeCancel(long handle, int token);
    private static native long nativeMessageId(long handle);
    private static native void nativeClose(long handle);
    private static native String nativeVersion();

    /** The APK marks its build as using the engine; the library only reports it. */
    private static native boolean nativePreferred();
}
