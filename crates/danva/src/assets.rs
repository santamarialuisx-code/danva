//! UI-side image assets. The document only stores `AssetId`s.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use danva_core::AssetId;
use gpui::RenderImage;
use image::{Frame, RgbaImage};

pub struct ImageAsset {
    pub id: AssetId,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub byte_len: u64,
    pub render: Arc<RenderImage>,
}

#[derive(Default)]
pub struct AssetStore {
    images: HashMap<AssetId, Arc<ImageAsset>>,
    /// Overridden by tests; production uses `%LOCALAPPDATA%/Danva/assets`.
    directory: Option<PathBuf>,
}

impl AssetStore {
    pub fn import_file(&mut self, path: &Path) -> Result<Arc<ImageAsset>, String> {
        let bytes = fs::read(path)
            .map_err(|error| format!("No se pudo leer {}: {error}", path.display()))?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Imagen")
            .to_string();
        self.import_bytes(name, bytes)
    }

    pub fn import_bytes(
        &mut self,
        name: String,
        bytes: Vec<u8>,
    ) -> Result<Arc<ImageAsset>, String> {
        if bytes.is_empty() {
            return Err("La imagen está vacía".to_string());
        }

        let hash = blake3::hash(&bytes).to_hex().to_string();
        let id = AssetId::new(hash);
        if let Some(asset) = self.images.get(&id) {
            return Ok(asset.clone());
        }

        let decoded = image::load_from_memory(&bytes)
            .map_err(|error| format!("No se pudo decodificar la imagen: {error}"))?;
        let mut rgba: RgbaImage = decoded.to_rgba8();
        let width = rgba.width();
        let height = rgba.height();

        // gpui's RenderImage expects BGRA bytes. `image::Frame` wraps an RGBA
        // buffer, so swap red and blue before handing it to the renderer.
        for pixel in rgba.pixels_mut() {
            let [red, green, blue, alpha] = pixel.0;
            pixel.0 = [blue, green, red, alpha];
        }
        if width == 0 || height == 0 {
            return Err("La imagen no tiene dimensiones válidas".to_string());
        }
        if u64::from(width) * u64::from(height) > 80_000_000 {
            return Err("La imagen es demasiado grande (máximo 80 megapíxeles)".to_string());
        }

        let render = Arc::new(RenderImage::new([Frame::new(rgba)]));
        self.save_original(&id, &bytes);

        let asset = Arc::new(ImageAsset {
            id: id.clone(),
            name,
            width,
            height,
            byte_len: bytes.len() as u64,
            render,
        });
        self.images.insert(id, asset.clone());
        Ok(asset)
    }

    pub fn get(&self, id: &AssetId) -> Option<&Arc<ImageAsset>> {
        self.images.get(id)
    }

    pub fn render(&self, id: &AssetId) -> Option<Arc<RenderImage>> {
        self.images.get(id).map(|asset| asset.render.clone())
    }

    fn save_original(&self, id: &AssetId, bytes: &[u8]) {
        let directory = self.directory.clone().unwrap_or_else(assets_directory);
        if fs::create_dir_all(&directory).is_err() {
            return;
        }
        let path = directory.join(format!("{}.img", id.as_str()));
        if !path.exists() {
            let _ = fs::write(path, bytes);
        }
    }

    #[cfg(test)]
    fn with_directory(directory: PathBuf) -> Self {
        Self {
            directory: Some(directory),
            ..Self::default()
        }
    }
}

fn assets_directory() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Danva")
        .join("assets")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn sample_png() -> Vec<u8> {
        let image = RgbaImage::from_pixel(4, 4, Rgba([120, 90, 255, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn import_decodes_and_dedupes_by_content() {
        let directory = std::env::temp_dir().join("danva-assets-test-dedupe");
        let _ = fs::remove_dir_all(&directory);
        let mut store = AssetStore::with_directory(directory.clone());
        let bytes = sample_png();
        let byte_len = bytes.len() as u64;

        let first = store
            .import_bytes("sample.png".to_string(), bytes.clone())
            .unwrap();
        let second = store.import_bytes("sample.png".to_string(), bytes).unwrap();

        assert_eq!(first.id, second.id);
        assert_eq!(first.width, 4);
        assert_eq!(first.height, 4);
        assert_eq!(first.byte_len, byte_len);
        assert_eq!(
            fs::read_dir(&directory)
                .unwrap()
                .filter_map(Result::ok)
                .count(),
            1
        );

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn invalid_image_bytes_are_rejected() {
        let directory = std::env::temp_dir().join("danva-assets-test-invalid");
        let mut store = AssetStore::with_directory(directory.clone());
        assert!(
            store
                .import_bytes("bad.png".to_string(), vec![1, 2, 3, 4])
                .is_err()
        );
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn imports_the_yoshi_fixture() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-assets/yoshi.jpg");
        // Yoshi is a local-only manual fixture and is ignored by git.
        if !path.exists() {
            return;
        }
        let directory = std::env::temp_dir().join("danva-assets-test-yoshi");
        let _ = fs::remove_dir_all(&directory);
        let mut store = AssetStore::with_directory(directory.clone());

        let asset = store.import_file(&path).unwrap();
        assert_eq!(asset.width, 735);
        assert_eq!(asset.height, 1027);
        assert!(asset.byte_len > 0);
        assert!(store.render(&asset.id).is_some());

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn render_image_uses_bgra_byte_order() {
        let directory = std::env::temp_dir().join("danva-assets-test-bgra");
        let _ = fs::remove_dir_all(&directory);
        let mut store = AssetStore::with_directory(directory.clone());

        let red = RgbaImage::from_pixel(1, 1, Rgba([255, 0, 0, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(red)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();

        let asset = store.import_bytes("red.png".to_string(), bytes).unwrap();
        assert_eq!(asset.render.as_bytes(0).unwrap(), &[0, 0, 255, 255]);

        let _ = fs::remove_dir_all(directory);
    }
}
