# Loki 3D

Loki 3D is an open 3D modeling, sculpting, painting, rigging and animation app, written in Rust, for the desktop and
Android first. It is part of the Loki suite beside Loki Text and Loki Grid, and is built the same way: a Rust engine
that does all the work through named commands, and a Compose Multiplatform window on top of it.

The build plan, with its phases, is here: [Loki 3D: build plan for an open 3D suite](https://claude.ai/artifact/XfLsJ4DfeCmzEyYngt1B5B).

## Where it stands

Phase 0 of the plan is done and phase 1 is under way. The 3D view draws and orbits on the desktop, and on Android it
draws straight onto a window surface of its own.

- `l3d-core` holds the scene: objects with ids, names, transforms and parents. Objects are empties or meshes.
- `l3d-mesh` holds triangle meshes, which it makes icospheres of, up to 1.3 million triangles for the plan's speed test. It also holds the editable mesh that phase 2's tools will work on: faces of any number of sides, with the links from each edge to its faces and from each vertex to its edges, so a tool can walk from one element to the next. Its starting shapes are made as quads where they can be, and a project file keeps them as polygons.
- `l3d-render` draws a view with wgpu: meshes, the ground grid and its axes, empties, and the pen test's strokes. It
  draws off screen and reads the pixels back, the plan's desktop path, or onto a window surface, Android's path.
- `l3d-modifiers` smooths a polygon cage with Catmull-Clark subdivision through Pixar's OpenSubdiv. The rest of the
  modifier stack comes in phase 2.
- `l3d-engine` holds the session and its commands: add an empty, a sphere or a smooth cube, or a starting shape made
  as polygons (plane, cube, circle, UV sphere, ico sphere, cylinder, cone, torus and grid, under Add › Mesh, which
  the window's Add mesh button lists), delete, select, move,
  rotate, scale, set a transform, rename, parent (keeping the object where it is in the world, unless asked not to),
  undo and redo, the five modes, and the view's commands (frame all, orbit, zoom, pan, pen test). Each command that
  changes the document is one undo step, and one that fails changes nothing. Object mode and Edit mode's selecting
  are built; the others are refused with the reason, so no tool pretends to work. In Edit mode a click picks a
  vertex, edge or face of the active mesh (the buttons over the view, or `mesh.selectVertices`, `mesh.selectEdges`
  and `mesh.selectFaces`, choose which), Shift adds to it, and `mesh.select` does the same by number. One hidden
  behind a surface can't be picked unless the view draws no faces or see-through ones. What is selected is drawn
  bigger and thicker as well as in the selection colour, and changing the kind keeps the same part of the mesh
  selected. The move, turn and scale handles then sit in the middle of the selection and drag it, with the mesh
  following as it goes (`mesh.move`, `mesh.rotate` and `mesh.scale` by numbers). Extrude pulls the
  selected faces out into new ones, with side faces joining them to the rest, and leaves them selected to drag
  further (`mesh.extrude`). Inset shrinks the selected faces inside a rim of new faces
  along their outline and selects the smaller faces (`mesh.inset`); both work on faces only for now. Loop cut
  splits the ring of four-sided faces that crosses one selected edge into even strips, stopping at a border or at a
  face that isn't four-sided, and selects the new ring (`mesh.loopCut`). Bevel cuts off each edge the selection covers
  with a narrow slanted face, closing the corners where bevelled edges meet, and selects the new faces
  (`mesh.bevel`). With the knife tool, a pen or mouse drag draws a straight line across the view that cuts the
  selected faces, or every face turned toward the view when no face is selected, where the line crosses them, and
  selects the new edges (`mesh.knife` with the line's ends in pixels). Bridge joins two loops or runs of border edges
  with a band of faces, pairing their vertices without a twist; with two faces selected it takes them out and joins
  their outlines, making a tunnel or a handle, and selects the new faces (`mesh.bridge`). Merge at Centre joins the selected
  vertices into one at their centre (`mesh.mergeAtCentre`), and Merge by Distance welds the selected vertices, or all of
  them when nothing is selected, that lie within a distance of each other in the world, a millimetre unless told
  otherwise (`mesh.mergeByDistance`); faces that close up go, and coincident faces become one. Mark Seam and Clear Seam
  mark the selected edges as UV seams, drawn thicker and in their own colour, or clear them (`mesh.markSeam`,
  `mesh.clearSeam`), and Unwrap lays every face out on the texture square, cut open along the seams, keeping each
  face's angles as near as it can and each piece at its size against the others (`mesh.unwrap`; `mesh.uvs`
  gives the layout). A piece that closes up with no seam to open it comes out folded over, and the app says so. A mesh read from a file is written
  from its edited shape once changed, without what the file kept for it besides its shape. Each mesh can carry a stack
  of modifiers, which change the shape the views draw and the exports write while leaving its polygons as they are, the
  cage Edit mode shows (`modifier.add`, `modifier.set`, `modifier.move`, `modifier.apply`, `modifier.remove`,
  `modifier.list`, and the Modifiers part of Properties). Mirror copies the mesh across the planes through its origin
  that are turned on, joining the halves where vertices lie on a plane, so half a model can be built and seen whole.
  Array repeats the mesh a number of times, each copy shifted by a share of the mesh's size and a further distance,
  and can join copies where their vertices meet, for rails, stairs and chains. Subdivision smooths the mesh with
  Catmull-Clark through OpenSubdiv, up to six times, so a rough cage draws as a rounded shape. Solidify gives a surface a
  thickness, growing a second shell inward, outward or both ways and closing the open edges with a rim. Boolean cuts another
  mesh object out of the mesh, joins the two or keeps only the space they share, and follows that object as it moves
  or changes shape. Applying the top modifier makes its result the mesh's own polygons. A project keeps each stack. It also holds the view's gestures, so every platform moves the camera the same way:
  mouse, touch (with palms ignored near a pen) and pen, which draws pressure and tilt strokes when the pen test is on.
  A click, tap or pen tap that doesn't move selects the object under it, and Shift adds to the selection;
  `view.pick` does the same for a point given by number. Selected meshes are tinted and their bounds outlined, and
  the outliner shows the same selection. With the move, turn or scale tool (`view.tool`, and the buttons over the
  view), the active object shows handles: arrows along the world's axes, rings around them, or lines with square ends
  along its own axes and a square in the middle for scaling evenly. Dragging a handle, by mouse, finger or pen, moves,
  turns or scales the selection as you go, and letting go makes it one `object.move`, `object.rotate` or
  `object.scale` undo step. A drag that misses the handles still moves the camera. Each view has its own shading
  (`view.shading`, and the buttons over the view): solid faces, a wireframe of the triangles' edges, solid faces with
  their edges, or see-through faces with their edges, which show what is behind or inside a mesh.
- The window (`loki-3d/`) shows the view with the mode rail, three panels in the dock and a status bar that gives the
  frame time, the triangles drawn and the pen's last reading. The outliner lists the objects as a tree and selects
  them; Properties renames the object picked last and types its position, rotation and scale (`object.rename`,
  `object.setTransform`); History lists the undo steps and undoes or redoes to any of them. Undo and redo are also
  buttons and the engine's shortcuts (Ctrl+Z, Ctrl+Shift+Z). In the view, arrow keys orbit, plus and minus zoom,
  Home frames everything and Delete deletes the selection.
  On Android the view is a `SurfaceView` the engine draws on, and its touch, pen, hover and wheel events go to the
  engine straight from Android's MotionEvents, with every batched sample and the pen's tilt and hover distance. That
  path hasn't been tried on a device yet.
- `native/opensubdiv` builds OpenSubdiv's CPU refiner from its source, with the `cc` crate and no CMake, and binds it
  through a thin C layer. It is a package of its own, outside the workspace, because calling C needs `unsafe`. It is
  built and tested on Linux; macOS, Windows and Android are set up but haven't been built yet.
- `l3d-io` reads glTF (`.gltf` with everything embedded, and `.glb`) and writes `.glb`, through craft-libs'
  `craft-mesh`. The engine opens a file in place of the document and saves the document back
  (`Session::open_gltf`, `Session::save_gltf`). What the scene can't hold yet (materials, UVs, skins, morph targets)
  is kept from the file it was opened from and written back, so a rigged file keeps its skin; a skin whose bone was
  deleted is left out, with a warning. Animations are read but not written yet, because `craft-mesh` doesn't write
  them; that needs a change in craft-libs.
- `l3d-io` also reads and writes USD (`.usda`, `.usdc` and `.usdz`) through the `openusd` crate, pure Rust
  (`Session::open_usd`, `Session::save_usd`). Only the file itself is read: references, payloads and sublayers that
  name other files aren't followed, and the warnings say so. A Z-up file or one in centimetres stands up in metres,
  and goes back out the way it came. A write starts from the file that was read, so materials and their bindings,
  other attributes, classes, variants and animation come back; links to a renamed or moved prim follow it, and an
  object keeps its own transform steps unless it was moved. `openusd` is MIT except for one file of schema data under
  the TOST licence, whose notice (`third-party/NOTICE.txt` in the crate) a release has to ship.
- `l3d-io` also reads and writes Loki 3D's own project file, `.loki3d` (`Session::open_project`,
  `Session::save_project`): a zip package holding `document.json` (the objects with their ids, names, parents and
  transforms, and a format version), each mesh as a small binary file, and the glTF or USD file the document was
  opened from, so what the scene doesn't model yet still goes back out when it is saved as glTF or USD again. Objects
  keep their ids, and the ids of deleted objects aren't handed out again after a reopen. A file from a newer version is
  refused with the reason; a damaged part (a mesh, a parent, a transform) is left out with a warning and the rest opens.
- `file.open` and `file.save` open and save files by name (`.loki3d`, `.glb`, `.gltf`, `.usda`, `.usdc`, `.usdz`, picked
  by the extension), but only inside the automation folders a session was given; a session without them refuses every
  path. A save writes the whole file beside the old one and then puts it in place, so a failed save leaves the old
  file as it was. The app will open files through the platform's own picker instead.
- `loki3d-cli mcp --automation-read-root DIR --automation-write-root DIR` serves MCP on stdin and stdout over one
  document, with three tools: `list_commands`, `run_command` and `query`. It refuses to start without both folders.
  Build it with `cargo build --release -p l3d-cli` and register `target/release/loki3d-cli` by its absolute path as a
  stdio server in your agent tool. `loki3d-cli commands` prints every command.
- The other crates are empty stubs that name the phase of the plan that fills them.

- `scripts/interop.sh` opens files Loki 3D wrote in other programs: USD in Pixar's own USD library, the one usdview
  reads files with, and GLB in Godot's glTF importer. It downloads both at pinned versions, checked against their
  hashes, so it isn't part of `scripts/check.sh`; CI runs it (`.github/workflows/interop.yml`) when the file code
  changes.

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
| `crates/l3d-cli` | `loki3d-cli`: the command list and the MCP server, without a window |
| `native/opensubdiv` | OpenSubdiv's source (unmodified, in `vendor/`) and its binding |
| `loki-3d/` | The Compose front end and its FFI crate (a Cargo workspace of its own, since the engine forbids `unsafe`) |

The renderer is pinned to wgpu 30, the version TextureCraft uses. AppThere's forks of
[TextureCraft](https://github.com/AppThere/texturecraft) and [MaterialCraft](https://github.com/AppThere/materialcraft)
are not used yet; the plan brings them in with painting and materials.

## Building

The engine:

```sh
scripts/check.sh   # fmt, clippy, tests, and cargo deny for licences and sources
```

OpenSubdiv is C++, so the engine needs a C++14 compiler: the system's on the desktops (g++ or clang on Linux, Xcode's
command-line tools on macOS, Visual Studio's on Windows) and the NDK's for Android.

The window needs Loki Text checked out beside this repository (`../loki-text`), because Loki Kit and the suite's
versions come from there, and JDK 17 or later:

```sh
loki-3d/scripts/build-desktop.sh run   # the desktop app
loki-3d/scripts/build-android.sh       # the Android APK; needs the Android SDK and NDK
loki-3d/scripts/check.sh               # the front end's checks, as CI runs them
```

## Clean room

Loki 3D is written from public papers, specifications and behaviour, never from another 3D app's source. Blender's
source is GPL, so nobody working on Loki 3D reads it. Subdivision uses OpenSubdiv, under Pixar's Apache-based
licence: its text and notice are in `native/opensubdiv/vendor/`, and must ship with
the app (it has no credits screen yet).

## Licence

MIT OR Apache-2.0, at your choice: see `LICENSE-MIT` and `LICENSE-APACHE`.
