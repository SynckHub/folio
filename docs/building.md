# Building Folio locally

## macOS

Use the Rust toolchain pinned in `rust-toolchain.toml` and select Xcode with
`xcode-select`. From the repository root:

```sh
cargo run --locked -p folio
script/shared bundle-macos
open "target/bundle/SynckHub Folio.app"
```

The script builds one release executable for the Rust host architecture and
ad-hoc signs the app for local use. It copies the fonts and their licences to
`Contents/Resources/fonts` and the starter templates to
`Contents/Resources/templates`. From `Contents/MacOS/folio`, resolve the
latter as `../Resources/templates`.

Finder can show a `.folio` directory as one document after the app launches.
To check the metadata and reveal a template package:

```text
$ plutil -lint "target/bundle/SynckHub Folio.app/Contents/Info.plist"
target/bundle/SynckHub Folio.app/Contents/Info.plist: OK
$ open -R "$PWD/templates/Services Agreement.folio"
```

Finder classifies the
template as `com.synckhub.folio.text`, which conforms to Apple's [package type][package].
Folio's archive type conforms to Apple's [ZIP type][zip]. The app also registers
as an alternate editor for [plain text][plain-text] and [Markdown][markdown].

Finder opens documents through the bundle's file-open handler. To check from a
terminal, run `open -a "$PWD/target/bundle/SynckHub Folio.app" "templates/Mutual NDA.folio"`.
The Folio executable also accepts one or more paths as command-line arguments.
To regenerate the macOS and Windows icons from the CC0 SVG, run
`apps/folio/render-icons-macos`.

[How a version is made](https://github.com/synckhub/shared/blob/main/docs/releasing.md) is for the installers.

`apps/folio/app.json` tells the shared scripts what they need to know of Folio: its names, its
identifier, where its releases are, the command it brings and the licences that Cargo does not know of.
`Info.plist` and `setup.iss` say what it opens on a Mac and on Windows.

## The shared code

What this app has in common with our other apps is in [synckhub/shared](https://github.com/synckhub/shared): the
frontend, the assistant, dictation, and the scripts that make and release an app. The `Cargo.toml` of the
workspace names one commit of it, and Cargo downloads that.

`script/shared` runs a script of that same commit, such as `script/shared install-macos`.

To change something in it, have both repositories in one folder:

```sh
cargo run --config ../shared/.cargo/local.toml
script/shared --local install-macos
```

This builds with `../shared` as it is now, and leaves the shared code out of `Cargo.lock` meanwhile. When the
change is pushed, `../shared/script/pin` makes this app name the last commit of `../shared`, and puts that right. Do it in Folio and in SynckHub PDF, on the same day. A change of
something in `vendor` of `shared` is not seen until then.

## The `folio` command

Agents and scripts work on documents and sheets with `folio`; `folio guide` says how,
and `folio mcp` serves the same as tools over the Model Context Protocol. The app's own
program has that name too, so the command stands beside it: at
`SynckHub Folio.app/Contents/Helpers/folio` on a Mac and in `bin\folio.exe` in the folder of the
app on Windows. **Settings → Agent → Let other agents use Folio** adds it to the terminal, and
its tools to Claude Code and Codex. `script/shared install-macos` links it in `~/.local/bin`.

In the repository it is the package `folio-cli`: `cargo run -p folio-cli -- guide`.

## Windows cross-build from macOS

Use `cargo-xwin`, LLVM with `clang-cl`, and the `x86_64-pc-windows-msvc` Rust
target. The workspace check passed with Rust 1.100.0 and cargo-xwin 0.23.1 on
Apple Silicon:

```sh
cargo xwin check --locked --target x86_64-pc-windows-msvc --workspace
```

The standard release build stops in `gpui_renderer_d3d11` 0.3.0:

```sh
cargo xwin build --locked --release --target x86_64-pc-windows-msvc -p folio --bin folio
```

GPUI compiles its shaders with `fxc.exe`, which only runs on Windows. Build the
release on Windows with a Windows SDK, or set `GPUI_SHADERS_DIR` to a directory
with the `.cso` files from a Windows build of the same GPUI version. GPUI also
publishes compiled shader archives in its [releases][gpui-releases]; no archive
has been matched to 0.3.0 yet.

For a link check from the Mac, with `llvm-rc` from LLVM and placeholder shaders:

```sh
cargo xwin rustc --locked --release --target x86_64-pc-windows-msvc -p folio --bin folio \
  --config 'profile.release.package.gpui_renderer_d3d11.debug-assertions=true'
```

The result cannot draw a window.

## Readable Git diffs for `.folio` files

Make sure that [`folio`](#the-folio-command) is on your `PATH` when Git runs.

In the repository that contains your documents, add this line to `.gitattributes`.

```gitattributes
*.folio diff=folio
```

Configure the diff driver in that repository.

```sh
git config --local diff.folio.textconv "folio text"
```

`git diff` now shows the documents and sheets in folio order, each followed by its
comment threads, the shared fields with sorted keys, and each asset's path,
size in bytes and SHA-256 digest. The driver reads the archive and writes the
text to standard output. To see the same view without Git, run
`folio text "Agreement.folio"`.

## Byte fidelity and recovery

`cargo test --workspace` includes the following safeguards.

- `all_corpus_and_starter_documents_save_unchanged` and
  `generated_documents_save_byte_exact_after_projection` cover loose text and
  whole-package saves, BOMs, mixed line endings and Unicode.
  `corpus_and_random_combinations_round_trip_each_caret` checks caret mapping.
- `commands_keep_unselected_boundaries_and_physical_endings` and the editor's
  transaction properties check untouched source, reparsing, and undo and redo
  of exact bytes and directed selections. The editor properties exercise
  formatted replacement, clipboard, table commands and both drag paths.
- `arbitrary_utf8_compares_reversibly_and_runs_semantic_projections` exercises
  compare, formulas, footnotes and numbering alongside the parser properties.
- `every_interrupted_zip_write_leaves_the_previous_package_intact` injects
  failures throughout ZIP output. Both archives and Folio recovery records
  use the same publication path. It full-syncs the file and syncs the
  destination directory on macOS, and flushes file data and requests a
  write-through rename on Windows. The child-process publication tests
  check complete generations at the write, sync, and rename boundaries.
- Folio checkpoints continuous typing every 500 ms while edits are pending,
  checkpoints committed fields immediately, and checkpoints all open members
  before publishing the first save of a staged folio. The isolated crash
  tests kill a child process at each of these points and reopen the recovery
  prompt to check exact sources, fields and staged assets. The corrupt-archive
  fixture verifies that an intact draft can be saved on its own and that a
  malformed sibling record stays on disk.
- Competing-writer tests replace the archive atomically from a second process.
  The editor retains the draft and lets the user save to a new path or confirm
  keeping their edits before retrying the original path. The file generation
  is checked after the replacement data is synced, immediately before
  publication. The generation check and the OS rename are separate operations.

[gpui-releases]: https://github.com/zed-industries/gpui/releases
[package]: https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/package
[zip]: https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/zip
[plain-text]: https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/plaintext
[markdown]: https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/markdown
