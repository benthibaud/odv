use blitz_traits::net::{Bytes as BlitzBytes, NetHandler, NetProvider, Request as BlitzRequest};
use odv_core::media::{
    avif_entry_name, decode_avif_to_png, is_valid_png, png_fallback_entry_name, validate_media_id,
};
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use super::OdvApp;

pub(super) struct OdvMediaNetProvider {
    pub(super) medias: Arc<RwLock<BTreeMap<String, Vec<u8>>>>,
}

impl OdvMediaNetProvider {
    pub(super) fn resolve_bytes(&self, url_path: &str) -> Option<Vec<u8>> {
        let file_name = url_path.strip_prefix("/medias/")?;
        let stem = file_name
            .strip_suffix(".avif")
            .or_else(|| file_name.strip_suffix(".png"))
            .unwrap_or(file_name);
        validate_media_id(stem).ok()?;
        let guard = match self.medias.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let png_key = png_fallback_entry_name(stem);
        if let Some(png) = guard.get(&png_key)
            && is_valid_png(png)
        {
            return Some(png.clone());
        }
        let avif_key = avif_entry_name(stem);
        if let Some(avif) = guard.get(&avif_key)
            && let Ok((png, _, _)) = decode_avif_to_png(avif)
        {
            return Some(png);
        }
        None
    }
}

impl NetProvider for OdvMediaNetProvider {
    fn fetch(&self, _doc_id: usize, request: BlitzRequest, handler: Box<dyn NetHandler>) {
        if let Some(bytes) = self.resolve_bytes(request.url.path()) {
            handler.bytes(request.url.to_string(), BlitzBytes::from(bytes));
        }
    }
}

impl OdvApp {
    pub(super) fn sync_media_store(&self) {
        let mut guard = match self.media_store.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = self.editor.medias().clone();
    }
}
