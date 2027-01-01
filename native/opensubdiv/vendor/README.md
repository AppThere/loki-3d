# OpenSubdiv 3.7.0, vendored

The CPU refiner of Pixar's OpenSubdiv, which Loki 3D builds with the `cc` crate in `../build.rs`.

- Source: https://github.com/PixarAnimationStudios/OpenSubdiv, tag `v3_7_0`, from
  https://github.com/PixarAnimationStudios/OpenSubdiv/archive/refs/tags/v3_7_0.tar.gz
  (sha256 `f843eb49daf20264007d807cbc64516a1fed9cdb1149aaf84ff47691d97491f9`).
- Kept: `opensubdiv/sdc`, `opensubdiv/vtr` and `opensubdiv/far` (subdivision rules, the refiner's tables and its
  public interface), `opensubdiv/version.h` and `opensubdiv/version.cpp`, `LICENSE.txt` and `NOTICE.txt`.
- Left out: `bfr` (face-by-face evaluation), `hbr` (the old half-edge refiner), the GPU and CPU evaluators
  (`osd`), and the examples, tests, documentation and build files. The three directories' `CMakeLists.txt` files are deleted; no other
  file is changed.
- Licence: the Tomorrow Open Source Technology licence 1.0 (`LICENSE.txt`), Apache 2.0 with its own trademark
  section. `NOTICE.txt` and `LICENSE.txt` must ship with every build of the app that includes OpenSubdiv; the app
  has no credits screen yet, so that is still to do before a release.

To move to a new release, replace these files with the same directories from its tarball, update this note, and run
`cargo test --manifest-path native/opensubdiv/Cargo.toml`.
