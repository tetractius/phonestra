# scrcpy-server (modified)

`scrcpy-server-v5.0.1-pr7055` is built from scrcpy's server source at tag `v5.0.1`
(commit `a60891aea193d92e7e5c3942700eca63f9d19a5f`), https://github.com/Genymobile/scrcpy.

Copyright (C) 2018 Genymobile
Copyright (C) 2018-2026 Romain Vimont

Licensed under the Apache License, Version 2.0 (see `LICENSE` in this folder).

**Modification**: `scrcpy-5.0.1-pr7055.patch` applies upstream pull request #7055
(https://github.com/Genymobile/scrcpy/pull/7055, merged upstream on 2026-12-10). On Android 17
and later it creates the virtual display with `VIRTUAL_DISPLAY_FLAG_ALLOWS_CONTENT_MODE_SWITCH`
instead of `SHOULD_SHOW_SYSTEM_DECORATIONS` + `OWN_CONTENT_ONLY`, and adds the
`API_37_ANDROID_17` constant that change needs. Nothing else differs from the tag. The file
`build-server.sh` reproduces the binary.

# Phonestra phone helper (derived code)

`android/helper/src/io/filtri/phonestra/helper/FakeContext.java` and `Workarounds.java`, built
into `android/out/phonestra-helper.jar`, are derived from scrcpy 5.0.1's
`server/src/main/java/com/genymobile/scrcpy/FakeContext.java`, `Workarounds.java` and
`wrappers/ActivityManager.java` (same copyright and Apache License 2.0 as above). They are
modified: a new package, only the context set-up kept, and a ContentResolver that also serves
unstable providers and releases the provider references it takes. Each file's header says so.
