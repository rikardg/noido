# macOS: noido.app's file types, reinstall and quarantine

Date: 2026-12-21. A small change to the bundle `noido --install` and
`--app-bundle` write. Covers #263 (its macOS half; Linux is #373) and
parts of #35 and #34.

## Problem

- Finder doesn't offer noido for EPUB and markdown, which it opens.
- `--install` says "Already installed" for a rebuilt binary with the same
  version, and keeps the old app.
- A quarantined noido binary passes the quarantine on to noido.app.
- Some small faults in the same code (#35), listed under Design.

## Found

- Info.plist claims only `com.adobe.pdf` and noido's own CBZ type
  (`app_bundle.rs:51-65`). The Open panel names its types again
  (`noido-macos/src/open_panel.rs:15-43`).
- macOS 15.8 itself declares `org.idpf.epub-container` (in CoreTypes).
  It does not declare `net.daringfireball.markdown`: on this Mac the
  declaration in use is Xcode's, and Claude's app has another. Without
  such an app, `.md` has no declared type to match a claim on.
- "Installed" means the same version and the same icon
  (`app_bundle.rs:326-330`). The version is only the commit, so a rebuild
  from the same commit looks the same. `codesign` changes the copy, so it
  can't be compared with the source binary.
- `std::fs::copy` (`app_bundle.rs:166`) keeps `com.apple.quarantine`, and
  signing keeps it too.
- `main.rs:94`: `--app-bundle` is in clap on every platform.
- The running-from check (`app_bundle.rs:239-246`) comes after
  `create_dir_all`. This is order only: an app noido runs from is in a
  directory that exists already, so nothing is wrongly created today.
- The old app is removed first and the new one built in its place. A
  failure loses the old app, and what is left is misread: without a
  plist it is "not noido's", and with one, though unsigned, it is
  "Already installed".

## Design

1. **File types.** Info.plist claims `org.idpf.epub-container` and
   `net.daringfireball.markdown`, role Viewer, rank Alternate. It imports
   the markdown type (`UTImportedTypeDeclarations`: extensions `md` and
   `markdown`, `text/markdown`, conforming to `public.plain-text`).
   Imported, not exported: the type isn't noido's, and an owner's
   declaration wins. EPUB needs no import. Plain text is not claimed.
   A type another app declares as conforming to a claimed one will
   probably be offered noido too, whether or not noido can read it.
   Accepted. (`.ibooks` isn't one on macOS 15.8: `com.apple.ibooks-container`
   conforms to `public.data` and `public.composite-content`, not to EPUB.)
2. **One place for the identifiers**: constants in a new module
   `noido-macos/src/types.rs`, built on every platform, used by the plist
   and the Open panel. The plist is tested on Linux too, so `gui-egui`
   depends on `noido-macos` everywhere; the crate is empty elsewhere but
   for these constants.
3. **Fingerprint.** `write_bundle` copies the binary, hashes the copy
   with blake3 (already a dependency) before anything changes it, and
   writes the hash to the plist as `NoidoBinary`. `plan_install` hashes
   the source binary only when the versions are equal; a different or
   missing fingerprint replaces the app. The icon is compiled into the
   binary, so the fingerprint covers it: the icon comparison and
   `stale_icon` go. A source binary that can't be read is an error, before
   anything is removed, whatever the installed version (see 6).
4. **Quarantine.** On macOS, `write_bundle` removes
   `com.apple.quarantine` from the copy, before signing, with
   `rustix::fs::removexattr` (rustix is a workspace dependency), and after
   the copy is made writable: a read-only file's attributes can't be
   removed, and the copy starts with the source's mode. A copy
   without it is fine; any other error fails the install. The source
   binary and all other attributes are left alone.
5. **Smaller things.**
   - The stale hint has its own words for a bundle without
     `NoidoVersion`, known by a version without a `+`.
   - The intro is printed only when there are steps to show, for
     `--install` and `--uninstall`.
   - The running-from check comes before `create_dir_all`, in a function
     of its own that a test can call.
   - `--app-bundle` exists in clap only on macOS. Its conflicts all sit
     on its own field, since clap applies them both ways. `main` takes
     the directory with `if let`, so the `unwrap()` arm and the
     non-macOS stub go.
   - `hint_if_stale` becomes a function of the binary, the home directory
     and the version that returns the hint; `main` prints it.
6. **The old app stays until the new one is ready**, for `--install` and
   `--app-bundle`. The new one is built and signed in `.noido-install`
   beside noido.app: hidden and without `.app`, so nothing takes it for
   an app, and on the same volume. Then the two change places in one step
   (`renameat_with`, `EXCHANGE`), the old one is deleted, and the new one
   is registered. Its name isn't in the signature.
   - An error before or in the exchange removes `.noido-install` and
     leaves the old app as it was. A volume that can't exchange (not
     APFS or HFS+) is such an error.
   - An old app that can't be deleted afterwards is a note that says
     where it is; the new one is installed.
   - An interrupted run can leave `.noido-install`. The next one that
     builds removes it if its plist has noido's identifier, and otherwise
     stops and names it. So the plist is written before the binary is
     copied, first without a fingerprint, then with the copy's.
   - Writing, signing and replacing are one step in the list shown.

## What the user sees

- Finder's Open With lists noido for `.epub`, `.md` and `.markdown`. The
  default apps don't change.
- `--install`: "This builds noido.app in ~/Applications from …, so Finder
  offers noido for PDFs, comics, EPUB and markdown. Your default apps
  stay as they are." Afterwards: "To open one of these with noido by
  default: select a file of that kind in Finder, Get Info, Open With:
  noido, Change All…"
- The steps, for a first install: "Write …/noido.app (noido
  0.1.0+abcdef12), signed ad hoc (codesign)" and "Register it with Launch
  Services (lsregister)". For a rebuild the first is "Replace …/noido.app
  (noido 0.1.0+abcdef12; a different build) with noido 0.1.0+abcdef12,
  signed ad hoc (codesign)". An app from before this change is replaced
  once this way.
- Nothing to do: only "Already installed: … Nothing to do."
- The old-bundle hint: "noido.app in ~/Applications is an older build
  (0.1.0), this is 0.1.0+abcdef12; noido --install updates it".
- `--help`, on every platform: "Reader and note taker for PDFs, comics,
  EPUB and markdown"; the file is a "PDF, CBZ, EPUB, markdown or text
  file, or a file: or noido: link, to open"; `--install` is "Add noido to
  the desktop's apps, so the file manager offers it", which names no
  types because Linux doesn't offer the new ones until #373.

## Tests

Each written first and watched failing where the behaviour is new; the
last group pins what holds already.

- The plist claims both types at Alternate, imports markdown with both
  extensions, and claims no `public.plain-text`.
- The Open panel's fallback identifiers and the plist's are the shared
  constants; the system resolves `epub` to the EPUB one.
- Same version and same bytes: nothing to do. Same version and other
  bytes: replaced. Same version, no fingerprint: replaced. After signing
  (macOS), still nothing to do.
- macOS: a source with quarantine and another attribute gives a copy with
  only the other, and keeps both itself. A source without it installs.
- The old-bundle hint's words. The hint function: none from inside a
  bundle, none without an app, one for another version.
- The intro is part of the text only when there are steps.
- Running-from: a real bundle in a temporary directory, not Cargo.toml.
- `--app-bundle` is unknown off macOS.
- A copy or a signing that fails (`false` for `codesign`) keeps the old
  app, or leaves nothing on a first install. A leftover of noido's is
  removed; anything else in its place is left and is an error. An old app
  that can't be deleted is a note. macOS: the signature holds after the
  exchange.
- Pinned: `--page` and `--uninstall` conflict with `--app-bundle`;
  `lsregister` exiting non-zero is a note, not an error.

By hand: after `--install`, Open With on an `.epub` and an `.md`; the
default apps are as before; `--install` twice, then after a rebuild.

## Left out

- The `.desktop` file (#373) and plain text.
- Notarizing (#34).
- In #35: `just app` registering a second bundle, the uninstall guards,
  and `proceed` being much the same in `desktop.rs`.
- The terminal hint still compares versions only: comparing fingerprints
  would hash a 40 MB binary at every launch.
