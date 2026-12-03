package org.vdsgram.lite;

import android.app.Activity;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.text.SpannableStringBuilder;
import android.text.style.StyleSpan;
import android.text.style.UnderlineSpan;
import android.text.style.StrikethroughSpan;
import android.view.Gravity;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.View;
import android.view.ViewGroup;
import android.widget.EditText;
import android.widget.FrameLayout;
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
    private String screen = "auth";
    private boolean openedChat;
    private int colorBackground, colorSurface, colorSurfaceAlt, colorPrimary, colorText, colorSecondary, colorDivider, colorDanger, colorHint;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        colorBackground = getResources().getColor(R.color.vds_background);
        colorSurface = getResources().getColor(R.color.vds_surface);
        colorSurfaceAlt = getResources().getColor(R.color.vds_surface_alt);
        colorPrimary = getResources().getColor(R.color.vds_primary);
        colorText = getResources().getColor(R.color.vds_text);
        colorSecondary = getResources().getColor(R.color.vds_text_secondary);
        colorDivider = getResources().getColor(R.color.vds_divider);
        colorDanger = getResources().getColor(R.color.vds_danger);
        colorHint = getResources().getColor(R.color.vds_hint);
        getWindow().setStatusBarColor(colorSurfaceAlt);
        getWindow().setNavigationBarColor(colorSurfaceAlt);
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR);
        getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(colorBackground));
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
            if (bytes.length == 0) {
                // The debug build has no credentials. The stock server list and
                // a sign-in with the client's own request flow are unavailable
                // without an api_id, so explain instead of showing a blank screen.
                showMissingBuild();
                return;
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

    private void showMissingBuild() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setGravity(Gravity.CENTER);
        box.setBackgroundColor(colorBackground);
        int pad = dp(28);
        box.setPadding(pad, pad, pad, pad);
        TextView title = new TextView(this);
        title.setText("VDSgram");
        title.setTextColor(colorText);
        title.setTextSize(24);
        title.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        TextView message = new TextView(this);
        message.setText("This build has no Telegram application credentials. Rebuild it with TG_API_ID and TG_API_HASH.");
        message.setTextColor(colorSecondary);
        message.setTextSize(15);
        message.setPadding(0, dp(12), 0, 0);
        box.addView(title);
        box.addView(message);
        setContentView(box);
    }

    private void showStartupError() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        int pad = dp(20);
        box.setPadding(pad, pad, pad, pad);
        box.setGravity(Gravity.CENTER);
        box.setBackgroundColor(colorBackground);
        TextView message = new TextView(this);
        message.setText("VDSgram could not open the Telegram session. Check the connection and try again.");
        message.setTextColor(colorText);
        box.addView(message);
        TextView retry = actionLabel("Try again", colorPrimary);
        retry.setOnClickListener(v -> startSession());
        box.addView(retry);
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
        try {
            View focused = getCurrentFocus();
            String focusedId = focused instanceof EditText && focused.getTag() instanceof String ? (String) focused.getTag() : null;
            String focusedValue = focusedId == null ? null : ((EditText) focused).getText().toString();
            int cursor = focusedId == null ? 0 : ((EditText) focused).getSelectionStart();
            JSONObject view = new JSONObject(json);
            String nextScreen = hasId(view, "composer") ? "chat" : (hasId(view, "phone") || hasId(view, "code") || hasId(view, "password") || hasId(view, "first_name") ? "auth" : (hasId(view, "search") ? "chats" : "other"));
            boolean enteringChat = "chat".equals(nextScreen) && !openedChat;
            screen = nextScreen;
            openedChat = "chat".equals(nextScreen);
            View root = buildRoot(view, enteringChat);
            setContentView(root);
            if (focusedId != null) {
                View replacement = root.findViewWithTag(focusedId);
                if (replacement instanceof EditText) {
                    EditText input = (EditText) replacement;
                    // Keep characters already typed while an asynchronous
                    // network event was being rendered.
                    if (!input.getText().toString().equals(focusedValue)) input.setText(focusedValue);
                    input.requestFocus();
                    input.setSelection(Math.max(0, Math.min(cursor, input.length())));
                }
            }
        }
        catch (Exception e) { Toast.makeText(this, "Cannot render this screen", Toast.LENGTH_SHORT).show(); }
    }

    private void send(JSONObject action, boolean input) {
        long session = handle;
        if (session == 0 || action == null) return;
        if (!input) redrawRequested = true;
        VdsgramNative.nativeAction(session, action.toString());
    }

    // ------------------------------------------------------------------
    // Chrome around the Rust screen: Telegram's header and message composer.
    // ------------------------------------------------------------------

    private boolean hasId(JSONObject node, String id) {
        if (id.equals(node.optString("id"))) return true;
        JSONArray children = node.optJSONArray("children");
        if (children != null) for (int i = 0; i < children.length(); i++) {
            JSONObject child = children.optJSONObject(i);
            if (child != null && hasId(child, id)) return true;
        }
        JSONObject tap = node.optJSONObject("child");
        return tap != null && hasId(tap, id);
    }

    /** The whole activity: Telegram's header, then the Rust screen. */
    private View buildRoot(JSONObject view, boolean enteringChat) throws Exception {
        FrameLayout frame = new FrameLayout(this);
        frame.setBackgroundColor(colorBackground);
        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setBackgroundColor(colorBackground);
        frame.addView(page, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        JSONObject screenNode = screenNode(view);
        if ("chat".equals(screen)) {
            String[] header = chatHeaderTexts(screenNode);
            page.addView(chatHeader(header[0], header[1]));
            // The Rust header row (avatar, title, status) is drawn by Android now.
            JSONObject withoutHeader = withoutFirstChild(screenNode);
            View conversation = render(withoutHeader, 0);
            page.addView(conversation, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
            if (enteringChat) {
                // The most recent messages are at the bottom, as in Telegram.
                conversation.post(() -> {
                    View list = findList(conversation);
                    if (list != null) list.setScrollY(list.getBottom());
                });
            }
        } else {
            page.addView(render(screenNode, 0), new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        }
        return frame;
    }

    /** The second child of the root column is the screen; the first is the status strip. */
    private JSONObject screenNode(JSONObject view) {
        JSONArray children = view.optJSONArray("children");
        if (children != null && children.length() > 1) {
            JSONObject screen = children.optJSONObject(1);
            if (screen != null) return screen;
        }
        return view;
    }

    private JSONObject withoutFirstChild(JSONObject node) {
        try {
            JSONObject copy = new JSONObject(node.toString());
            JSONArray children = copy.optJSONArray("children");
            if (children != null) {
                JSONArray kept = new JSONArray();
                for (int i = 1; i < children.length(); i++) kept.put(children.get(i));
                copy.put("children", kept);
            }
            return copy;
        } catch (Exception ignored) {
            return node;
        }
    }

    private View chatHeader(String title, String subtitle) {
        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setBackgroundColor(colorSurface);
        bar.setPadding(dp(4), dp(6), dp(8), dp(6));
        TextView back = new TextView(this);
        back.setText("\u2039");
        back.setTextSize(30);
        back.setGravity(Gravity.CENTER);
        back.setTextColor(colorPrimary);
        back.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        back.setOnClickListener(v -> goBack());
        bar.addView(back, new LinearLayout.LayoutParams(dp(44), dp(48)));
        TextView heading = new TextView(this);
        heading.setText(title == null || title.isEmpty() ? "Chat" : title);
        heading.setTextSize(17);
        heading.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        heading.setTextColor(colorText);
        heading.setSingleLine(true);
        heading.setEllipsize(android.text.TextUtils.TruncateAt.END);
        if (subtitle != null && !subtitle.isEmpty()) {
            TextView status = new TextView(this);
            status.setText(subtitle);
            status.setTextSize(12);
            status.setTextColor(colorSecondary);
            status.setSingleLine(true);
            LinearLayout column = new LinearLayout(this);
            column.setOrientation(LinearLayout.VERTICAL);
            column.setPadding(0, dp(4), 0, dp(4));
            column.addView(heading);
            column.addView(status);
            bar.addView(column, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        } else {
            heading.setPadding(0, dp(4), 0, dp(4));
            bar.addView(heading, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        }
        return bar;
    }

    /** Title and status from the conversation header of `vdsgram-ui`. */
    private String[] chatHeaderTexts(JSONObject screen) {
        String[] result = new String[] { "Chat", "" };
        JSONArray children = screen.optJSONArray("children");
        if (children == null || children.length() == 0) return result;
        JSONObject header = children.optJSONObject(0);
        if (header == null) return result;
        String title = findAvatarTitle(header);
        if (title != null) result[0] = title;
        JSONArray row = header.optJSONArray("children");
        if (row != null) for (int i = 0; i < row.length(); i++) {
            JSONObject child = row.optJSONObject(i);
            if (child == null || !"column".equals(child.optString("type"))) continue;
            String secondary = findSecondaryText(child);
            if (secondary != null) result[1] = secondary;
            break;
        }
        return result;
    }

    private void goBack() {
        openedChat = false;
        sendJson("{\"type\":\"back\"}", false);
    }

    private void sendJson(String json, boolean input) {
        long session = handle;
        if (session == 0) return;
        if (!input) redrawRequested = true;
        VdsgramNative.nativeAction(session, json);
    }

    private View findList(View view) {
        if (view instanceof ScrollView) return view;
        if (view instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) {
                View found = findList(group.getChildAt(i));
                if (found != null) return found;
            }
        }
        return null;
    }

    private JSONObject findId(JSONObject node, String id) {
        if (id.equals(node.optString("id"))) return node;
        JSONArray children = node.optJSONArray("children");
        if (children != null) for (int i = 0; i < children.length(); i++) {
            JSONObject child = children.optJSONObject(i);
            if (child != null) {
                JSONObject found = findId(child, id);
                if (found != null) return found;
            }
        }
        return null;
    }

    private String findAvatarTitle(JSONObject node) {
        if ("avatar".equals(node.optString("type"))) return node.optString("title");
        JSONArray children = node.optJSONArray("children");
        if (children != null) for (int i = 0; i < children.length(); i++) {
            JSONObject child = children.optJSONObject(i);
            if (child != null) {
                String found = findAvatarTitle(child);
                if (found != null) return found;
            }
        }
        return null;
    }

    private String findSecondaryText(JSONObject node) {
        JSONArray children = node.optJSONArray("children");
        if (children == null) return null;
        for (int i = children.length() - 1; i >= 0; i--) {
            JSONObject child = children.optJSONObject(i);
            if (child == null) continue;
            if ("text".equals(child.optString("type"))) {
                JSONArray spans = child.optJSONArray("spans");
                if (spans != null && spans.length() > 0) return spans.optJSONObject(0).optString("text");
            }
        }
        return null;
    }

    private TextView actionLabel(String label, int color) {
        TextView view = new TextView(this);
        view.setText(label);
        view.setTextSize(15);
        view.setTextColor(color);
        view.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        view.setGravity(Gravity.CENTER);
        view.setPadding(dp(12), dp(10), dp(12), dp(10));
        return view;
    }

    private View render(JSONObject node, int depth) throws Exception {
        String type = node.optString("type");
        if (type.equals("column") || type.equals("row") || type.equals("list")) {
            LinearLayout layout = new LinearLayout(this);
            layout.setOrientation(type.equals("row") ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
            applyStyle(layout, node.optJSONObject("style"));
            JSONObject layoutStyle = node.optJSONObject("style");
            if (layoutStyle != null) {
                if ("center".equals(layoutStyle.optString("justify"))) layout.setGravity(Gravity.CENTER_VERTICAL);
                if (type.equals("row") && "center".equals(layoutStyle.optString("align"))) layout.setGravity(Gravity.CENTER_VERTICAL);
            }
            JSONArray children = node.optJSONArray("children");
            if (children != null) for (int i = 0; i < children.length(); i++) {
                JSONObject child = children.optJSONObject(i);
                if (child == null) continue;
                View view = render(child, depth + 1);
                LinearLayout.LayoutParams params;
                String childType = child.optString("type");
                boolean fills = "list".equals(childType) || (depth == 0 && i == 1);
                if (type.equals("row")) {
                    JSONObject childStyle = child.optJSONObject("style");
                    String width = childStyle == null ? "auto" : childStyle.optString("width", "auto");
                    boolean flex = width.startsWith("flex:");
                    params = new LinearLayout.LayoutParams(flex ? 0 : ViewGroup.LayoutParams.WRAP_CONTENT,
                            ViewGroup.LayoutParams.WRAP_CONTENT, flex ? 1 : 0);
                } else if (fills) {
                    // Only the conversation/list area takes the remaining height,
                    // so headers, hints and the composer stay their natural size.
                    params = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1);
                } else {
                    params = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                }
                JSONObject childStyle = child.optJSONObject("style");
                if (childStyle != null) {
                    JSONObject margin = childStyle.optJSONObject("margin");
                    if (margin != null) params.setMargins(dp(margin.optInt("left")), dp(margin.optInt("top")), dp(margin.optInt("right")), dp(margin.optInt("bottom")));
                    int minHeight = childStyle.optInt("min_height", 0);
                    if (minHeight > 0) view.setMinimumHeight(dp(minHeight));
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
            input.setTag(id);
            input.setSingleLine(!node.optBoolean("multiline"));
            if (node.optBoolean("secure")) input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
            input.setHint(node.optString("placeholder"));
            input.setText(node.optString("value"));
            input.setTextSize(16);
            input.setHintTextColor(Color.rgb(140, 147, 158));
            applyStyle(input, node.optJSONObject("style"));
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
            TextView button = new TextView(this);
            button.setText(node.optString("label"));
            button.setGravity(Gravity.CENTER);
            button.setTextSize(15);
            button.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
            button.setMinHeight(dp(40));
            JSONObject action = node.optJSONObject("action");
            boolean composer = action != null && "send_message".equals(action.optString("type"));
            if (composer) button.setTextSize(14);
            button.setEnabled(composer || node.optBoolean("enabled", true));
            button.setAlpha(button.isEnabled() ? 1f : 0.5f);
            JSONObject style = node.optJSONObject("style");
            applyStyle(button, style);
            boolean filled = style != null && style.optString("background", "null") != "null"
                    && !"null".equals(style.optString("background", "null"));
            if (filled) {
                // Filled actions span the screen, as Telegram's "Next" does.
                button.setPadding(dp(16), dp(14), dp(16), dp(14));
                if ("send_message".equals(action == null ? "" : action.optString("type"))) button.setMinHeight(dp(42));
            } else {
                button.setTextSize(14);
                button.setMinHeight(0);
                button.setMinimumHeight(0);
                button.setPadding(dp(6), dp(6), dp(6), dp(6));
            }
            button.setOnClickListener(v -> send(action, false));
            return button;
        }
        if (type.equals("tap")) {
            View child = render(node.getJSONObject("child"), depth + 1);
            JSONObject action = node.optJSONObject("action");
            child.setOnClickListener(v -> send(action, false));
            return child;
        }
        TextView text = new TextView(this);
        text.setTextColor(Color.rgb(17, 24, 39));
        text.setTextSize(15);
        if (type.equals("text")) {
            SpannableStringBuilder content = new SpannableStringBuilder();
            JSONArray spans = node.optJSONArray("spans");
            if (spans != null) for (int i = 0; i < spans.length(); i++) {
                JSONObject span = spans.optJSONObject(i);
                if (span == null) continue;
                String value = span.optString("text");
                // This host does not yet have a spoiler-reveal action. Never
                // show hidden text as if it were ordinary content.
                if (span.optBoolean("spoiler")) value = "••••";
                int start = content.length();
                content.append(value);
                int end = content.length();
                if (start == end) continue;
                int flags = android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE;
                if (span.optBoolean("bold")) content.setSpan(new StyleSpan(Typeface.BOLD), start, end, flags);
                if (span.optBoolean("italic")) content.setSpan(new StyleSpan(Typeface.ITALIC), start, end, flags);
                if (span.optBoolean("underline")) content.setSpan(new UnderlineSpan(), start, end, flags);
                if (span.optBoolean("strike")) content.setSpan(new StrikethroughSpan(), start, end, flags);
            }
            text.setText(content);
        } else if (type.equals("avatar")) {
            String title = node.optString("title").trim();
            String initial = title.isEmpty() ? "?" : title.substring(0, title.offsetByCodePoints(0, 1)).toUpperCase(java.util.Locale.getDefault());
            text.setText(initial);
            text.setGravity(Gravity.CENTER);
            text.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
            text.setTextColor(Color.WHITE);
            text.setTextSize(18);
            text.setBackground(rounded(parseColor(node.optString("color"), Color.rgb(47, 128, 237)), 48));
            text.setMinWidth(dp(48));
            text.setMinHeight(dp(48));
        } else if (type.equals("badge")) {
            text.setText(node.optString("text"));
            text.setGravity(Gravity.CENTER);
        } else if (type.equals("image")) text.setText(node.optString("label", "Image"));
        else if (type.equals("divider")) {
            text.setMinHeight(dp(1));
            text.setBackgroundColor(Color.rgb(229, 231, 235));
        } else if (type.equals("spacer")) {
            int size = dp((int) Math.round(node.optDouble("size", 0)));
            text.setHeight(size > 0 ? size : 0);
            text.setMinHeight(size > 0 ? size : 0);
        }
        applyStyle(text, node.optJSONObject("style"));
        return text;
    }

    private int parseColor(String hex, int fallback) {
        try {
            // Rust emits #RRGGBBAA; Android's parser expects #AARRGGBB.
            if (hex.length() == 9 && hex.charAt(0) == '#') hex = "#" + hex.substring(7, 9) + hex.substring(1, 7);
            return Color.parseColor(hex);
        } catch (Exception ignored) { return fallback; }
    }

    private GradientDrawable rounded(int color, float radius) {
        GradientDrawable shape = new GradientDrawable();
        shape.setColor(color);
        shape.setCornerRadius(dp((int) radius));
        return shape;
    }

    private void applyStyle(View view, JSONObject style) {
        if (style == null) return;
        String background = style.optString("background", "");
        if (!background.isEmpty() && !"null".equals(background)) {
            view.setBackground(rounded(parseColor(background, Color.TRANSPARENT), (float) style.optDouble("radius", 0)));
            if (view instanceof EditText) {
                ((EditText) view).setBackground(rounded(parseColor(background, Color.WHITE), (float) Math.max(8, style.optDouble("radius", 8))));
            }
        }
        JSONObject padding = style.optJSONObject("padding");
        if (padding != null) {
            int left = dp(padding.optInt("left"));
            int top = dp(padding.optInt("top"));
            int right = dp(padding.optInt("right"));
            int bottom = dp(padding.optInt("bottom"));
            // Use a usable minimum touch target even when Rust omitted padding.
            if (view instanceof EditText && left + top + right + bottom == 0) {
                left = right = dp(12); top = bottom = dp(10);
            }
            view.setPadding(left, top, right, bottom);
        }
        if (view instanceof TextView) {
            TextView text = (TextView) view;
            String foreground = style.optString("foreground", "");
            if (!foreground.isEmpty() && !"null".equals(foreground)) text.setTextColor(parseColor(foreground, Color.BLACK));
            double fontSize = style.optDouble("font_size", 0);
            if (fontSize > 0) text.setTextSize((float) fontSize);
            if ("bold".equals(style.optString("weight"))) text.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
            int maxLines = style.optInt("max_lines", 0);
            if (maxLines > 0) { text.setMaxLines(maxLines); text.setEllipsize(android.text.TextUtils.TruncateAt.END); }
        }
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
