# 0004: Android

Date: 2026-12-10 · Status: accepted (first build; not yet tried on a phone)

## Context

Gerard asked for Midlander on Android phones as well as macOS 12 and Windows. The app is Tauri 2, which builds for Android from the same code: the Rust shell becomes a native library and the interface runs in Android's System WebView.

## Decisions

1. **One codebase.** The editor, layout engine and formats are unchanged. Platform differences are in the shell (`app/src-tauri`) and a few places in the interface, decided by `onPhone` in `app/src/bridge.ts`.
2. **Shell.** Menus, window events, Finder/Explorer file opening and the single-instance plugin are desktop-only (`src/desktop.rs`, `cfg(desktop)`). File reading and writing that both platforms share is in `src/script.rs`. On Android, Open and Save use the system file picker, which returns `content://` addresses rather than paths; those are read and written with `tauri-plugin-fs`. A script is recognised by what's inside it (document.json or document.xml), because the picker doesn't always give a file name. Fade In files are still never written: the shell refuses any target named `.fadein`. If Android only gave read access to an opened script, Save asks where to save instead.
3. **No menu bar on a phone,** so the interface shows a toolbar: New, Open, Save, the element list (which stands in for Tab and Cmd+1–7, as phone keyboards have neither), Undo, Redo, Bold, Italic, Underline, Zoom out/in and Fit.
4. **Writing view on phones.** A whole page is too wide for a phone: fitting it made the text about 11 pixels high (Gerard's first test on his phone, 2026-12-10). Phones therefore open in a *writing view*: the same layout engine lays the script out with the text column narrowed to the screen at full-size (16 px) type and every element's indents shrunk in proportion (`phoneDocument` in `app/src/pageModel.ts`), as one continuous sheet. Line breaks, caret and taps all still come from Midlander's layout, never the browser's. A **Pages** button switches to the real printed pages (fitted to the text width, scrolled to its left edge), and **Writing** switches back; in the writing view the zoom buttons become text size (A− / A+). The toolbar wraps onto two rows so every button is visible. Pages wider than the window can now be scrolled sideways on every platform (they used to be centred in a way that cut off their left edge).
5. **On-screen keyboards.** Android keyboards compose whole words and often send Return and Backspace as input events rather than key presses. The editor now:
   - shows composed text on the page as it's typed, and commits it as one edit when the word is finished (this also shows the accent after Option+E on a Mac);
   - handles `insertLineBreak` / `insertParagraph` (Return) and `deleteContent…` / `deleteWord…` (Backspace, Delete) input events;
   - keeps two spaces in the hidden text field on phones, because keyboards only send Backspace when there's something to delete;
   - updates its working state as each event arrives, not at the next screen update, so a finished word followed at once by a space can't overwrite each other. (This was a real bug, found by the simulated-keyboard test.)
6. **Building.** GitHub Actions builds `Midlander.apk` (64-bit and 32-bit ARM phones, Android 7+) alongside the Mac and Windows installers. The Android project is generated fresh by `tauri android init` on each build (it's in `.gitignore`).
7. **Signing.** Android installs only signed apps, and installs an update over an older build only if both were signed with the same key. With repository secrets `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD` (key alias `midlander`) every build uses that key. Without them, each build is signed with a temporary key, so the previous build must be uninstalled first. Scripts saved through the file picker are outside the app and survive an uninstall.

## Consequences and limits

- The app is installed by hand from the APK ("sideloaded"), not from Google Play. Publishing on Play needs a Google developer account and its review.
- Not on phones yet: Cut/Copy/Paste and selecting with a finger (taps place the caret; a long press does nothing), autosave. Android can close a backgrounded app, so save before switching away.
- Android-specific code compiles only on GitHub's build machines (the Android toolchain isn't available in the development workspace). It has been exercised in a phone-sized browser with simulated keyboard events, not on a real phone.
- iPhone and iPad aren't built: that needs a Mac with Xcode, an Apple developer account and App Store/TestFlight distribution.
