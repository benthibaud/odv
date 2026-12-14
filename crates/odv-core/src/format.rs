use crate::ast::{CURRENT_SCHEMA_VERSION, DocumentAst};
use crate::media::{
    MediaError, avif_entry_name, decode_avif_to_png, encode_rgba8_to_avif_and_png,
    import_image_as_avif_and_png, is_valid_png, png_fallback_entry_name, validate_media_id,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Error)]
pub enum FormatError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Missing required archive entry: {0}")]
    MissingEntry(&'static str),
    #[error("Unsupported schema version {found} (max supported: {max_supported})")]
    UnsupportedSchemaVersion { found: u32, max_supported: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OdvMetadata {
    pub schema_version: u32,
    pub title: String,
    #[serde(default)]
    pub author: String,
    pub language: String,
    pub created_with: String,
}

/// Complete in-memory representation of a `.odv` ZIP container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OdvPackage {
    pub meta: OdvMetadata,
    pub document: DocumentAst,
    pub styles: BTreeMap<String, String>,
    pub medias: BTreeMap<String, Vec<u8>>,
}

impl OdvPackage {
    pub fn new(document: DocumentAst) -> Self {
        let meta = OdvMetadata {
            schema_version: CURRENT_SCHEMA_VERSION,
            title: document.title.clone(),
            author: document.author.clone(),
            language: document.language.clone(),
            created_with: concat!("odv-core/", env!("CARGO_PKG_VERSION")).to_string(),
        };
        Self {
            meta,
            document,
            styles: BTreeMap::new(),
            medias: BTreeMap::new(),
        }
    }

    pub fn write_to_bytes(&self) -> Result<Vec<u8>, FormatError> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

            zip.start_file("meta.json", options)?;
            let meta_json = serde_json::to_vec_pretty(&self.meta)?;
            zip.write_all(&meta_json)?;

            zip.start_file("document.json", options)?;
            let doc_json = serde_json::to_vec_pretty(&self.document)?;
            zip.write_all(&doc_json)?;

            for (name, css) in &self.styles {
                let entry_name = format!("styles/{name}");
                zip.start_file(entry_name, options)?;
                zip.write_all(css.as_bytes())?;
            }

            for (name, bytes) in &self.medias {
                let entry_name = format!("medias/{name}");
                zip.start_file(entry_name, options)?;
                zip.write_all(bytes)?;
            }

            zip.finish()?;
        }
        Ok(cursor.into_inner())
    }

    pub fn read_from_bytes(bytes: &[u8]) -> Result<Self, FormatError> {
        let cursor = Cursor::new(bytes);
        let mut archive = ZipArchive::new(cursor)?;

        let meta: OdvMetadata = {
            let mut file = archive
                .by_name("meta.json")
                .map_err(|_| FormatError::MissingEntry("meta.json"))?;
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)?;
            serde_json::from_slice(&buf)?
        };

        if meta.schema_version > CURRENT_SCHEMA_VERSION {
            return Err(FormatError::UnsupportedSchemaVersion {
                found: meta.schema_version,
                max_supported: CURRENT_SCHEMA_VERSION,
            });
        }

        let document: DocumentAst = {
            let mut file = archive
                .by_name("document.json")
                .map_err(|_| FormatError::MissingEntry("document.json"))?;
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)?;
            serde_json::from_slice(&buf)?
        };

        if document.schema_version > CURRENT_SCHEMA_VERSION {
            return Err(FormatError::UnsupportedSchemaVersion {
                found: document.schema_version,
                max_supported: CURRENT_SCHEMA_VERSION,
            });
        }

        let mut styles = BTreeMap::new();
        let mut medias = BTreeMap::new();

        for idx in 0..archive.len() {
            let mut entry = archive.by_index(idx)?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_string();
            if let Some(style_name) = name.strip_prefix("styles/") {
                let mut css = String::new();
                entry.read_to_string(&mut css)?;
                styles.insert(style_name.to_string(), css);
            } else if let Some(media_name) = name.strip_prefix("medias/") {
                let mut data = Vec::new();
                entry.read_to_end(&mut data)?;
                medias.insert(media_name.to_string(), data);
            }
        }

        Ok(Self {
            meta,
            document,
            styles,
            medias,
        })
    }

    pub fn save_to_file(&self, path: &Path) -> Result<(), FormatError> {
        static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

        let bytes = self.write_to_bytes()?;
        // Verify ZIP integrity in memory before touching disk.
        let _ = Self::read_from_bytes(&bytes)?;

        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("document.odv");
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{file_name}.odv.tmp.{}.{seq}", std::process::id());
        let tmp_path = parent.join(tmp_name);

        let write_res = (|| -> Result<(), FormatError> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;
            file.write_all(&bytes)?;
            file.flush()?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(err) = write_res {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }

        // Re-read the temporary file from disk and validate the ZIP archive before atomic rename.
        let disk_bytes = match std::fs::read(&tmp_path) {
            Ok(data) => data,
            Err(err) => {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(FormatError::Io(err));
            }
        };
        if let Err(err) = Self::read_from_bytes(&disk_bytes) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }

        if let Err(err) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(FormatError::Io(err));
        }

        if let Ok(dir) = std::fs::File::open(parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    }

    pub fn load_from_file(path: &Path) -> Result<Self, FormatError> {
        let bytes = std::fs::read(path)?;
        Self::read_from_bytes(&bytes)
    }

    /// Encode raw RGBA8 pixels as AVIF + static PNG fallback and store both in `medias/`.
    pub fn attach_media_rgba8(
        &mut self,
        id: &str,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<(String, String), MediaError> {
        validate_media_id(id)?;
        let encoded = encode_rgba8_to_avif_and_png(width, height, rgba, 75, 8)?;
        let avif_name = avif_entry_name(id);
        let png_name = png_fallback_entry_name(id);
        self.medias.insert(avif_name.clone(), encoded.avif_bytes);
        self.medias.insert(png_name.clone(), encoded.png_bytes);
        Ok((avif_name, png_name))
    }

    /// Decode any supported raster image bytes and store AVIF + static PNG fallback in `medias/`.
    pub fn attach_media_bytes(
        &mut self,
        id: &str,
        input_bytes: &[u8],
    ) -> Result<(String, String), MediaError> {
        validate_media_id(id)?;
        let encoded = import_image_as_avif_and_png(input_bytes, 75, 8)?;
        let avif_name = avif_entry_name(id);
        let png_name = png_fallback_entry_name(id);
        self.medias.insert(avif_name.clone(), encoded.avif_bytes);
        self.medias.insert(png_name.clone(), encoded.png_bytes);
        Ok((avif_name, png_name))
    }

    /// Resolve a static PNG fallback for `id`, returning `{id}.png` if present and valid,
    /// or decoding `{id}.avif` to PNG in pure Rust.
    pub fn resolve_png_fallback(&self, id: &str) -> Result<Vec<u8>, MediaError> {
        validate_media_id(id)?;
        let png_name = png_fallback_entry_name(id);
        if let Some(png_bytes) = self.medias.get(&png_name)
            && is_valid_png(png_bytes)
        {
            return Ok(png_bytes.clone());
        }
        let avif_name = avif_entry_name(id);
        let avif_bytes = self
            .medias
            .get(&avif_name)
            .ok_or_else(|| MediaError::NotFound(avif_name.clone()))?;
        let (png_bytes, _, _) = decode_avif_to_png(avif_bytes)?;
        Ok(png_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Visibility;

    #[test]
    fn contract_odv_zip_roundtrip_and_schema_version_check() {
        let mut doc = DocumentAst::new("Archive Contract", "fr");
        doc.push_heading(1, "Introduction", Some("Slide bullet".into()));
        doc.push_paragraph("Explanatory text.", Visibility::All);

        let mut pkg = OdvPackage::new(doc);
        pkg.styles
            .insert("tokens.css".into(), ":root { --scale: 1.25; }".into());
        pkg.medias.insert("figure.avif".into(), vec![0, 1, 2, 3]);

        let bytes = pkg
            .write_to_bytes()
            .expect("ZIP serialization must succeed");
        let restored =
            OdvPackage::read_from_bytes(&bytes).expect("ZIP deserialization must succeed");

        assert_eq!(restored.meta.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(restored.document, pkg.document);
        assert_eq!(restored.styles, pkg.styles);
        assert_eq!(restored.medias, pkg.medias);

        // Reject future schema versions cleanly
        let mut future_pkg = pkg;
        future_pkg.meta.schema_version = CURRENT_SCHEMA_VERSION + 99;
        let future_bytes = future_pkg.write_to_bytes().unwrap();
        let err = OdvPackage::read_from_bytes(&future_bytes).unwrap_err();
        assert!(matches!(
            err,
            FormatError::UnsupportedSchemaVersion {
                found: 100,
                max_supported: 1
            }
        ));
    }

    #[test]
    fn contract_atomic_save_to_file_preserves_target_and_leaves_no_tmp() {
        let test_dir =
            std::env::temp_dir().join(format!("odv_atomic_save_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&test_dir);
        std::fs::create_dir_all(&test_dir).expect("temp dir must be created");

        let target = test_dir.join("doc.odv");

        let mut doc1 = DocumentAst::new("First Version", "en");
        doc1.push_paragraph("Initial content.", Visibility::All);
        let pkg1 = OdvPackage::new(doc1.clone());
        pkg1.save_to_file(&target)
            .expect("initial atomic save must succeed");

        let entries_after_first: Vec<String> = std::fs::read_dir(&test_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries_after_first, vec!["doc.odv".to_string()]);
        assert_eq!(OdvPackage::load_from_file(&target).unwrap().document, doc1);

        let mut doc2 = DocumentAst::new("Second Version", "fr");
        doc2.push_paragraph("Updated content.", Visibility::All);
        let pkg2 = OdvPackage::new(doc2.clone());
        pkg2.save_to_file(&target)
            .expect("second atomic save must overwrite target");

        let entries_after_second: Vec<String> = std::fs::read_dir(&test_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries_after_second, vec!["doc.odv".to_string()]);
        assert_eq!(OdvPackage::load_from_file(&target).unwrap().document, doc2);

        let missing_dir_target = test_dir.join("nonexistent_subdir").join("doc.odv");
        let err = pkg2.save_to_file(&missing_dir_target).unwrap_err();
        assert!(matches!(err, FormatError::Io(_)));
        assert_eq!(OdvPackage::load_from_file(&target).unwrap().document, doc2);

        let _ = std::fs::remove_dir_all(&test_dir);
    }
}
