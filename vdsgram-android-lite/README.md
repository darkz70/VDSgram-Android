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

The APK reads the application's Telegram API ID and hash from configuration
embedded at build time, and opens directly to the phone sign-in screen. GitHub
Actions obtains these values from `TG_API_ID` and `TG_API_HASH`; they are not
committed to this repository. **Anyone with the APK can extract them:** GitHub
Secrets protects the build inputs, not the distributed application. Do not
put personal passwords, login codes or session keys in these fields. Pull
request builds use inert placeholders and cannot sign in. Local builders must
provide `app/build/generated/vdsgram-assets/telegram-app.json` with keys
`api_id` (integer) and `api_hash` (string) before invoking Gradle.

The Telegram session is stored in app-private storage; Android backup is
disabled. Screenshots are allowed and can capture messages and login details. Do not share login codes, 2FA passwords, or session
files. Use a separate test account: unofficial clients can be restricted by
Telegram.

The Android renderer is intentionally minimal and not fully implemented; media,
broadcast channels and many Telegram features are unavailable. It has not been
tested on a real Android device or with a logged-in Telegram account. Size and
functionality are not comparable to Telegram's complete APK. This does not
modify or remove the existing legacy Android app.
