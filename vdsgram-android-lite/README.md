# VDSgram experimental lightweight Android shell

This separate Android host does **not** depend on the legacy Telegram Android
project, its assets, or its media libraries. It renders the Rust UI tree using
Android framework widgets and connects to the experimental grammers JNI worker.
The Rust Android bridge still contains legacy backend code and dependencies;
this first step does not yet remove the old Rust stack. This is a debug build,
not a polished or complete Telegram replacement.

GitHub Actions builds `vdsgram-lite-arm64-debug-apk`. In **Actions → CI → a
successful run → Artifacts**, download it and unzip the APK. It supports only
64-bit ARM (arm64-v8a), Android 7.0 or newer. Debug signing keys may differ
between CI runs, so updates may require uninstalling the old debug app; that
will erase its private session data. This is not a release build.

The host prompts for the user's own Telegram API application ID and hash on
launch. They are not taken from GitHub secrets or embedded in the APK, and the
configuration screen does not persist them. The Telegram session is stored in
app-private storage; Android backup and screenshots are disabled. Do not share
login codes, 2FA passwords, API credentials, or session files. Use a separate
test account: unofficial clients can be restricted by Telegram.

The Android renderer is intentionally minimal and not fully implemented; media,
broadcast channels and many Telegram features are unavailable. It has not been
tested on a real Android device or with a logged-in Telegram account. Size and
functionality are not comparable to Telegram's complete APK. This does not
modify or remove the existing legacy Android app.
