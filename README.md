# Loki 3D

Loki 3D is an open 3D modeling, sculpting, painting, rigging and animation app, written in Rust, for the desktop and
Android first. It is part of the Loki suite beside Loki Text and Loki Grid, and is built the same way: a Rust engine
that does all the work through named commands, and a Compose Multiplatform window on top of it.

The build plan, with its phases, is here: [Loki 3D: build plan for an open 3D suite](https://claude.ai/artifact/XfLsJ4DfeCmzEyYngt1B5B).

## Where it stands

This is the first commit. The scene and the command interface work; nothing draws in 3D yet.

- `l3d-core` holds the scene: objects with ids, names, transforms and parents.
- `l3d-engine` holds the session and its commands: add and delete an empty, and the five modes. Only Object mode is
  built; the others are refused with the reason, so no tool pretends to work.
- The other crates are empty stubs that name the phase of the plan that fills them.
- The window (`loki-3d/`) opens on the desktop and Android with the mode rail, an outliner and a status bar. Where the
  3D view will be, it says that the view isn't built yet.

Phase 0 of the plan comes next: the wgpu viewport.

## Layout

| Path | What it is |
|---|---|
| `crates/l3d-core` | Scene, ids and transforms |
| `crates/l3d-engine` | Session, command registry, the control-protocol calls |
| `crates/l3d-mesh`, `l3d-ops`, `l3d-modifiers` | Meshes, edit operations and modifiers (phase 2) |
| `crates/l3d-sculpt` | Sculpting (phase 3) |
| `crates/l3d-paint` | Texture painting, on the TextureCraft fork (phase 4) |
| `crates/l3d-rig`, `l3d-anim` | Rigging and animation (phases 5 and 6) |
| `crates/l3d-eval`, `l3d-io`, `l3d-render` | Scene evaluation, import and export, the wgpu renderer |
| `crates/l3d-automation` | The MCP server for agents |
| `loki-3d/` | The Compose front end and its FFI crate (a Cargo workspace of its own, since the engine forbids `unsafe`) |

The renderer is pinned to wgpu 30, the version TextureCraft uses. AppThere's forks of
[TextureCraft](https://github.com/AppThere/texturecraft) and [MaterialCraft](https://github.com/AppThere/materialcraft)
are not used yet; the plan brings them in with painting and materials.

## Building

The engine:

```sh
scripts/check.sh   # fmt, clippy, tests, and cargo deny for licences and sources
```

The window needs Loki Text checked out beside this repository (`../loki-text`), because Loki Kit and the suite's
versions come from there, and JDK 17 or later:

```sh
loki-3d/scripts/build-desktop.sh run   # the desktop app
loki-3d/scripts/build-android.sh       # the Android APK; needs the Android SDK and NDK
loki-3d/scripts/check.sh               # the front end's checks, as CI runs them
```

## Clean room

Loki 3D is written from public papers, specifications and behaviour, never from another 3D app's source. Blender's
source is GPL, so nobody working on Loki 3D reads it. For subdivision the plan uses OpenSubdiv, under its own
Apache-based licence.

## Licence

MIT OR Apache-2.0, at your choice: see `LICENSE-MIT` and `LICENSE-APACHE`.
