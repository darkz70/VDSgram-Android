package org.vdsgram.bridge;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * One VDSgram session, with a thread that waits for changes.
 *
 * <pre>{@code
 * Vdsgram vdsgram = new Vdsgram(configJson, new Vdsgram.Listener() {
 *     public void onView(String viewJson) {
 *         // draw the screen
 *     }
 *
 *     public void onEvent(JSONObject event) {
 *         // a message arrived, the connection went down, ...
 *     }
 * });
 * vdsgram.start();
 * vdsgram.send("{\"type\":\"back\"}");
 * // ...
 * vdsgram.close();
 * }</pre>
 *
 * <p>{@link Listener#onView(String)} and {@link Listener#onEvent(JSONObject)} are called on the
 * background thread. A listener that touches views has to post to the main thread itself.
 */
public final class Vdsgram {
    public interface Listener {
        /** The screen changed; {@code viewJson} is the new view tree. */
        void onView(String viewJson);

        /** Something happened on the client side. */
        void onEvent(JSONObject event);
    }

    private static final int POLL_TIMEOUT_MS = 1000;

    private volatile long handle;
    private final Listener listener;
    private Thread thread;
    private volatile boolean running;

    /**
     * Opens a session.
     *
     * @throws IllegalArgumentException when the native library refuses the configuration
     */
    public Vdsgram(String configJson, Listener listener) {
        this.handle = VdsgramNative.open(configJson);
        this.listener = listener;
        if (handle == 0) {
            throw new IllegalArgumentException("VDSgram: the configuration is not usable");
        }
    }

    /** Whether the session is open. */
    public boolean isOpen() {
        return handle != 0;
    }

    /** Starts waiting for changes, and shows the first screen. */
    public synchronized void start() {
        if (running || handle == 0) {
            return;
        }
        running = true;
        thread = new Thread(this::loop, "vdsgram-poll");
        thread.setDaemon(true);
        thread.start();
    }

    /** Posts an action of the user, as JSON. */
    public boolean send(String actionJson) {
        long handle = this.handle;
        return handle != 0 && VdsgramNative.action(handle, actionJson);
    }

    /** The current screen, as JSON. */
    public String view() {
        long handle = this.handle;
        return handle == 0 ? null : VdsgramNative.view(handle);
    }

    private void loop() {
        long revision = -1;
        while (running) {
            long handle = this.handle;
            if (handle == 0) {
                break;
            }
            String answer = VdsgramNative.poll(handle, POLL_TIMEOUT_MS);
            if (answer == null) {
                break;
            }
            try {
                JSONObject json = new JSONObject(answer);
                JSONArray events = json.optJSONArray("events");
                if (events != null) {
                    for (int i = 0; i < events.length(); i++) {
                        JSONObject event = events.optJSONObject(i);
                        if (event != null) {
                            listener.onEvent(event);
                        }
                    }
                }
                long now = json.optLong("revision", revision);
                if (now != revision) {
                    revision = now;
                    String view = VdsgramNative.view(handle);
                    if (view != null) {
                        listener.onView(view);
                    }
                }
            } catch (JSONException e) {
                // An answer that cannot be read is not worth stopping for.
            }
        }
    }

    /** Stops the session. Closing twice is harmless. */
    public synchronized void close() {
        running = false;
        if (thread != null) {
            thread.interrupt();
            thread = null;
        }
        long handle = this.handle;
        if (handle != 0) {
            this.handle = 0;
            VdsgramNative.close(handle);
        }
    }
}
