package org.vdsgram.lite;

import android.app.Activity;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;
import org.json.JSONArray;
import org.json.JSONObject;
import org.vdsgram.bridge.VdsgramNative;

/** Experimental Android host. All account state and networking stay in Rust. */
public final class MainActivity extends Activity {
    private final Handler main = new Handler(Looper.getMainLooper());
    private volatile long handle;
    private volatile boolean running;
    private volatile boolean redrawRequested;
    private long generation;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().setFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE,
                android.view.WindowManager.LayoutParams.FLAG_SECURE);
        startSession();
    }

    private void startSession() {
        try {
            // Application API credentials are packaged at build time, like
            // other Telegram clients; they are not end-user login details.
            byte[] bytes;
            try (java.io.InputStream in = getAssets().open("telegram-app.json");
                 java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream()) {
                byte[] buffer = new byte[1024];
                int length;
                while ((length = in.read(buffer)) != -1) {
                    if (out.size() + length > 4096) throw new IllegalStateException("Invalid application configuration");
                    out.write(buffer, 0, length);
                }
                bytes = out.toByteArray();
            }
            JSONObject config = new JSONObject(new String(bytes, java.nio.charset.StandardCharsets.UTF_8));
            if (config.optInt("api_id") <= 0 || config.optString("api_hash").isEmpty())
                throw new IllegalStateException("Missing application API configuration");
            config.put("backend", "grammers");
            config.put("data_dir", getFilesDir().getAbsolutePath());
            long opened = VdsgramNative.nativeOpen(config.toString());
            if (opened == 0) throw new IllegalStateException("The session is still closing or could not be opened");
            handle = opened;
            startPolling(opened);
        } catch (Exception error) {
            showStartupError();
        }
    }

    private void showStartupError() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        int pad = dp(20);
        box.setPadding(pad, pad, pad, pad);
        TextView message = new TextView(this);
        message.setText("Не удалось открыть VDSgram. Проверьте настройки сборки или попробуйте ещё раз.");
        box.addView(message);
        Button retry = new Button(this);
        retry.setText("Повторить");
        retry.setOnClickListener(v -> startSession());
        box.addView(retry);
        setContentView(box);
    }

    private void startPolling(long session) {
        running = true;
        long currentGeneration = ++generation;
        renderCurrent(session, currentGeneration);
        Thread thread = new Thread(() -> {
            long revision = -1;
            while (running && handle == session) {
                String result = VdsgramNative.nativePoll(session, 1000);
                if (result == null) break;
                try {
                    JSONObject poll = new JSONObject(result);
                    long next = poll.optLong("revision", revision);
                    JSONArray events = poll.optJSONArray("events");
                    boolean hasEvents = events != null && events.length() > 0;
                    boolean force = redrawRequested;
                    if (next != revision && (hasEvents || force || revision < 0)) {
                        redrawRequested = false;
                        main.post(() -> renderCurrent(session, currentGeneration));
                    }
                    revision = next;
                    if (events != null) {
                        for (int i = 0; i < events.length(); i++) {
                            JSONObject event = events.optJSONObject(i);
                            if (event != null && "logged_out".equals(event.optString("type"))) {
                                main.post(() -> {
                                    if (handle == session && generation == currentGeneration) {
                                        stopSession();
                                        // Let the previous worker finish revoking and
                                        // cleaning up its session before reopening.
                                        main.postDelayed(this::startSession, 1000);
                                    }
                                });
                            }
                        }
                    }
                } catch (Exception ignored) { }
            }
        }, "vdsgram-poll");
        thread.setDaemon(true);
        thread.start();
    }

    private void renderCurrent(long session, long expectedGeneration) {
        if (handle != session || generation != expectedGeneration || isFinishing()) return;
        String json = VdsgramNative.nativeView(session);
        if (json == null) return;
        try { setContentView(render(new JSONObject(json))); }
        catch (Exception e) { Toast.makeText(this, "Cannot render this screen", Toast.LENGTH_SHORT).show(); }
    }

    private void send(JSONObject action, boolean input) {
        long session = handle;
        if (session == 0 || action == null) return;
        if (!input) redrawRequested = true;
        VdsgramNative.nativeAction(session, action.toString());
    }

    private View render(JSONObject node) throws Exception {
        String type = node.optString("type");
        if (type.equals("column") || type.equals("row") || type.equals("list")) {
            LinearLayout layout = new LinearLayout(this);
            layout.setOrientation(type.equals("row") ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
            JSONArray children = node.optJSONArray("children");
            if (children != null) for (int i = 0; i < children.length(); i++) {
                JSONObject child = children.optJSONObject(i);
                if (child == null) continue;
                View view = render(child);
                LinearLayout.LayoutParams params;
                if (type.equals("row")) {
                    JSONObject childStyle = child.optJSONObject("style");
                    String width = childStyle == null ? "auto" : childStyle.optString("width", "auto");
                    boolean flex = width.startsWith("flex:");
                    params = new LinearLayout.LayoutParams(flex ? 0 : ViewGroup.LayoutParams.WRAP_CONTENT,
                            ViewGroup.LayoutParams.WRAP_CONTENT, flex ? 1 : 0);
                } else if (type.equals("column") && hasList(child)) {
                    // Give the conversation/list area the remaining height so
                    // headers and the composer remain visible on small screens.
                    params = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1);
                } else {
                    params = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                }
                layout.addView(view, params);
            }
            if (type.equals("list")) {
                ScrollView scroll = new ScrollView(this);
                scroll.addView(layout);
                return scroll;
            }
            return layout;
        }
        if (type.equals("input")) {
            EditText input = new EditText(this);
            String id = node.optString("id");
            input.setSingleLine(!node.optBoolean("multiline"));
            if (node.optBoolean("secure")) input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
            input.setHint(node.optString("placeholder"));
            input.setText(node.optString("value"));
            input.addTextChangedListener(new TextWatcher() {
                public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                public void onTextChanged(CharSequence s, int start, int before, int count) {
                    try { send(new JSONObject().put("type", "input_changed").put("id", id).put("value", s.toString()), true); }
                    catch (Exception ignored) { }
                }
                public void afterTextChanged(Editable s) {}
            });
            return input;
        }
        if (type.equals("button")) {
            Button button = new Button(this);
            button.setText(node.optString("label"));
            JSONObject action = node.optJSONObject("action");
            // Input changes do not reconstruct the screen, so the initially
            // disabled composer button must remain tappable; Rust rejects an
            // empty draft and is the authority for whether sending is valid.
            boolean composer = action != null && "send_message".equals(action.optString("type"));
            button.setEnabled(composer || node.optBoolean("enabled", true));
            button.setOnClickListener(v -> send(action, false));
            return button;
        }
        if (type.equals("tap")) {
            View child = render(node.getJSONObject("child"));
            JSONObject action = node.optJSONObject("action");
            child.setOnClickListener(v -> send(action, false));
            return child;
        }
        TextView text = new TextView(this);
        if (type.equals("text")) {
            StringBuilder content = new StringBuilder();
            JSONArray spans = node.optJSONArray("spans");
            if (spans != null) for (int i = 0; i < spans.length(); i++) {
                JSONObject span = spans.optJSONObject(i);
                if (span != null) content.append(span.optString("text"));
            }
            text.setText(content.toString());
        } else if (type.equals("avatar")) text.setText(node.optString("title"));
        else if (type.equals("badge")) text.setText(node.optString("text"));
        else if (type.equals("image")) text.setText(node.optString("label", "Image"));
        else if (type.equals("divider")) text.setText("────────");
        text.setPadding(dp(4), dp(4), dp(4), dp(4));
        return text;
    }

    private boolean hasList(JSONObject node) {
        if ("list".equals(node.optString("type"))) return true;
        JSONArray children = node.optJSONArray("children");
        if (children != null) for (int i = 0; i < children.length(); i++) {
            JSONObject child = children.optJSONObject(i);
            if (child != null && hasList(child)) return true;
        }
        return false;
    }

    private int dp(int value) { return (int)(value * getResources().getDisplayMetrics().density + 0.5f); }

    @Override public void onBackPressed() {
        if (handle == 0) { super.onBackPressed(); return; }
        try { send(new JSONObject().put("type", "back"), false); }
        catch (Exception ignored) { }
    }

    private void stopSession() {
        running = false;
        ++generation;
        long old = handle;
        handle = 0;
        if (old != 0) VdsgramNative.nativeClose(old);
    }

    @Override protected void onDestroy() { stopSession(); super.onDestroy(); }
}
