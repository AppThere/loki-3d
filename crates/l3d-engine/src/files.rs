//! Opening and saving files by name, kept inside the folders the session was given.
//!
//! A session reads and writes files only inside its automation folders ([`Session::set_file_roots`]): the CLI and
//! the MCP server set them from `--automation-read-root` and `--automation-write-root`. A session without them refuses
//! every path, so nothing an agent sends reaches a file it wasn't given. The app opens files through the platform's
//! own picker and hands the engine bytes instead.

use std::path::{Path, PathBuf};

use craft_mcp::roots::{Access, Roots};
use serde_json::{Value, json};

use crate::{Session, UsdFormat};

/// The largest file `file.open` reads, so a huge file is refused before it is loaded.
const MAX_FILE: u64 = 1 << 30;

/// The kinds of file a document opens from and saves to, named by their extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Project,
    Gltf,
    Usd(UsdFormat),
}

impl Kind {
    fn of(path: &Path) -> Result<Kind, String> {
        let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        match ext.as_str() {
            "loki3d" => Ok(Kind::Project),
            "glb" | "gltf" => Ok(Kind::Gltf),
            "usda" => Ok(Kind::Usd(UsdFormat::Usda)),
            "usdc" | "usd" => Ok(Kind::Usd(UsdFormat::Usdc)),
            "usdz" => Ok(Kind::Usd(UsdFormat::Usdz)),
            _ => Err(format!("{} isn't a kind of file Loki 3D opens or saves: use .loki3d, .glb, .gltf, .usda, .usdc or .usdz", path.display())),
        }
    }
}

fn path_param(params: &Value) -> Result<PathBuf, String> {
    params.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()).map(PathBuf::from).ok_or_else(|| "needs a \"path\"".to_owned())
}

impl Session {
    /// The folders file commands may read from and write to. Until this is called, they refuse every path.
    pub fn set_file_roots(&mut self, roots: Roots) {
        self.roots = Some(roots);
    }

    fn checked(&self, path: &Path, access: Access) -> Result<PathBuf, String> {
        let roots = self.roots.as_ref().ok_or("this session has no automation folders, so it opens and saves no files by name")?;
        roots.check(path, access).map_err(|e| e.to_string())
    }

    /// `file.open`: reads a file in place of the document and answers what was left out.
    pub(crate) fn open_file(&mut self, params: &Value) -> Result<Value, String> {
        let asked = path_param(params)?;
        let kind = Kind::of(&asked)?;
        let path = self.checked(&asked, Access::Read)?;
        let size = std::fs::metadata(&path).map_err(|e| format!("couldn't read {}: {e}", asked.display()))?.len();
        if size > MAX_FILE {
            return Err(format!("{} is larger than the 1 GiB Loki 3D opens", asked.display()));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("couldn't read {}: {e}", asked.display()))?;
        let warnings = match kind {
            Kind::Project => self.open_project(&bytes)?,
            Kind::Gltf => self.open_gltf(&bytes)?,
            Kind::Usd(_) => self.open_usd(&bytes)?,
        };
        self.path = (kind == Kind::Project).then_some(asked);
        Ok(json!({"warnings": warnings, "objects": self.scene.objects().len()}))
    }

    /// `file.save`: writes the document to `path`, or back to the project it was opened from or last saved as, in the
    /// kind of file its extension names. The file is written whole beside the old one and then put in its place, so a
    /// failed save leaves the old file as it was.
    pub(crate) fn save_file(&mut self, params: &Value) -> Result<Value, String> {
        let asked = match params.get("path") {
            Some(_) => path_param(params)?,
            None => self.path.clone().ok_or("this document hasn't been saved yet, so it needs a \"path\"")?,
        };
        let kind = Kind::of(&asked)?;
        let path = self.checked(&asked, Access::Write)?;
        let (bytes, warnings) = match kind {
            Kind::Project => (self.save_project()?, Vec::new()),
            Kind::Gltf => self.save_gltf()?,
            Kind::Usd(format) => self.save_usd(format)?,
        };
        let name = path.file_name().ok_or_else(|| format!("{} names no file", asked.display()))?;
        let mut partial = name.to_os_string();
        partial.push(".partial");
        let partial = path.with_file_name(partial);
        let written = std::fs::write(&partial, &bytes).and_then(|()| std::fs::rename(&partial, &path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&partial);
            return Err(format!("couldn't write {}: {e}", asked.display()));
        }
        if kind == Kind::Project {
            self.path = Some(asked);
        }
        Ok(json!({"bytes": bytes.len(), "warnings": warnings}))
    }
}
