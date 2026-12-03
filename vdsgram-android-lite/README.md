# VDSgram Android host

This is the app the CI build publishes as `vdsgram-lite-arm64-debug-apk`. It
renders the Rust screen tree (`vdsgram-ui` JSON) with Android framework widgets
and connects to the Rust Telegram worker through the existing JNI bridge
(`vdsgram/crates/vdsgram-android`). It does not use the legacy Telegram Android
project, its assets, or its media libraries.

The host draws the Telegram-style chrome around the Rust screen: the chat
header with a back arrow and the chat title/status, chat rows with avatars,
times and unread badges, message bubbles, and the composer. Colours come from
`app/src/main/res/values/colors.xml` and match `vdsgram-ui`'s light theme.

GitHub Actions builds the APK. In **Actions → CI → a successful run →
Artifacts**, download it and unzip the APK. It supports only 64-bit ARM
(arm64-v8a), Android 6.0 or newer. Debug signing keys may differ between CI
runs, so updates may require uninstalling the old debug app; that erases its
private session data. This is not a release build.

The APK reads the application's Telegram API ID and hash from configuration
embedded at build time, and opens directly to the phone sign-in screen. GitHub
Actions obtains these values from `TG_API_ID` and `TG_API_HASH`; they are not
committed to this repository. **Anyone with the APK can extract them:** GitHub
Secrets protects the build inputs, not the distributed application. Pull
request builds use inert placeholders: they compile, start, and show a short
"no application credentials" screen instead of a sign-in form. Local builders
must provide `app/build/generated/vdsgram-assets/telegram-app.json` with keys
`api_id` (integer) and `api_hash` (string) before invoking Gradle.

The Telegram session is stored in app-private storage; Android backup is
disabled. Screenshots are allowed and can capture messages and login details.
Do not share login codes, 2FA passwords, or session files. Use a separate test
account: unofficial clients can be restricted by Telegram.

Media, broadcast channels and many Telegram features are unavailable. The app
has not been tested on a real Android device or with a logged-in Telegram
account. This does not modify or remove the existing legacy Android project.
