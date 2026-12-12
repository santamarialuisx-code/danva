//! Local inference helpers for Danva.
//!
//! The first model is U2-Net, a background-removal network that uses standard
//! convolution ops (unlike BiRefNet's DeformConv) and therefore works with
//! DirectML/CPU ONNX Runtime builds.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result};
use image::imageops::FilterType;
use image::{GrayImage, Luma, RgbaImage};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;

pub const U2NET_INPUT_SIZE: u32 = 320;
const IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];
/// Tracing more than this many pixels is slow and produces huge SVGs; the
/// vector result scales to the document anyway.
pub const MAX_VECTOR_DIMENSION: u32 = 2048;
pub const MAX_VECTOR_COLORS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorImage {
    pub svg: String,
    pub width: u32,
    pub height: u32,
}

/// ONNX Runtime allows a single environment per process, and loading the
/// 176 MB U2-Net model takes a while, so keep one session alive and reuse it.
struct Engine {
    _environment: Environment,
    model_path: PathBuf,
    input_name: String,
    session: Session,
}

static ENGINE: OnceLock<Mutex<Option<Engine>>> = OnceLock::new();

/// Run U2-Net on an image and save an RGBA PNG with the background removed.
pub fn remove_background(model_path: &Path, input_path: &Path, output_path: &Path) -> Result<()> {
    let source = open_rgba(input_path)?;
    let (width, height) = source.dimensions();
    if width == 0 || height == 0 {
        anyhow::bail!("La imagen no tiene dimensiones válidas");
    }

    let resized = image::imageops::resize(
        &source,
        U2NET_INPUT_SIZE,
        U2NET_INPUT_SIZE,
        FilterType::Lanczos3,
    );
    let tensor_data = preprocess(&resized);
    let mask = run_mask(model_path, tensor_data)?;
    let mask = image::imageops::resize(&mask, width, height, FilterType::Lanczos3);
    let mut cutout = source;
    for (x, y, pixel) in cutout.enumerate_pixels_mut() {
        pixel[3] = mask.get_pixel(x, y)[0];
    }

    cutout
        .save(output_path)
        .with_context(|| format!("No se pudo guardar {}", output_path.display()))?;
    Ok(())
}

/// Trace a raster asset into SVG with VTracer. This is model-free and CPU-only.
pub fn vectorize(input_path: &Path) -> Result<VectorImage> {
    let source = open_rgba(input_path)?;
    let (width, height) = source.dimensions();
    if width == 0 || height == 0 {
        anyhow::bail!("La imagen no tiene dimensiones válidas");
    }

    let longest = width.max(height);
    let source = if longest > MAX_VECTOR_DIMENSION {
        let scale = MAX_VECTOR_DIMENSION as f32 / longest as f32;
        let width = ((width as f32 * scale).round() as u32).max(1);
        let height = ((height as f32 * scale).round() as u32).max(1);
        image::imageops::resize(&source, width, height, FilterType::Lanczos3)
    } else {
        source
    };
    let (width, height) = source.dimensions();

    let image = vtracer::ColorImage {
        pixels: source.into_raw(),
        width: width as usize,
        height: height as usize,
    };
    let mut config = vtracer::Config::from_preset(vtracer::Preset::Poster);
    config.hierarchical = vtracer::Hierarchical::Cutout;
    config.max_colors = Some(MAX_VECTOR_COLORS);
    // Merge the antialiased pixels that sit between two flat colors. Without
    // this, VTracer traces thin halo layers around every outline.
    config.layer_difference = 32;
    config.filter_speckle = 16;
    config.simplify = Some(1.0);
    config.optimize = 2;

    let svg = config
        .build()
        .context("No se pudo preparar VTracer")?
        .to_svg(&image)
        .context("VTracer no pudo generar el SVG")?;
    Ok(VectorImage { svg, width, height })
}

fn open_rgba(path: &Path) -> Result<RgbaImage> {
    // Assets are content-addressed with a generic `.img` extension, so detect
    // the real format from the file contents instead of trusting the suffix.
    Ok(image::ImageReader::open(path)
        .with_context(|| format!("No se pudo abrir {}", path.display()))?
        .with_guessed_format()
        .with_context(|| format!("No se pudo detectar el formato de {}", path.display()))?
        .decode()
        .with_context(|| format!("No se pudo decodificar {}", path.display()))?
        .to_rgba8())
}

fn run_mask(model_path: &Path, tensor_data: Vec<f32>) -> Result<GrayImage> {
    let lock = ENGINE.get_or_init(|| Mutex::new(None));
    let mut guard = lock
        .lock()
        .map_err(|_| anyhow::anyhow!("El motor de IA quedó bloqueado"))?;

    let needs_load = match guard.as_ref() {
        Some(engine) => engine.model_path != model_path,
        None => true,
    };
    if needs_load {
        let environment = match guard.as_ref() {
            Some(engine) => engine._environment.clone(),
            None => ort::init()
                .with_name("danva")
                .build()
                .context("No se pudo iniciar ONNX Runtime")?,
        };
        let session = Session::builder(&environment)
            .context("No se pudo crear la sesión de ONNX Runtime")?
            .commit_from_file(model_path)
            .with_context(|| format!("No se pudo cargar el modelo {}", model_path.display()))?;
        let input_name = session
            .inputs()
            .first()
            .context("El modelo no declara entradas")?
            .name()
            .to_string();
        *guard = Some(Engine {
            _environment: environment,
            model_path: model_path.to_path_buf(),
            input_name,
            session,
        });
    }

    let engine = guard.as_mut().expect("engine initialized above");
    let input_name = engine.input_name.clone();
    let input = Tensor::from_array((
        [
            1usize,
            3,
            U2NET_INPUT_SIZE as usize,
            U2NET_INPUT_SIZE as usize,
        ],
        tensor_data,
    ))
    .context("No se pudo crear el tensor de entrada")?;

    let outputs = engine
        .session
        .run(ort::inputs![input_name.as_str() => input])
        .context("Falló la inferencia de U2-Net")?;
    let prediction = outputs[0]
        .try_extract_array::<f32>()
        .context("La salida del modelo no es un tensor f32")?;

    Ok(normalized_mask(&prediction))
}

/// U2-Net preprocessing: RGB, ImageNet mean/std, NCHW, 320x320.
fn preprocess(image: &RgbaImage) -> Vec<f32> {
    let max_value = image
        .pixels()
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let size = U2NET_INPUT_SIZE as usize;
    let mut tensor = vec![0.0f32; 3 * size * size];

    for y in 0..size {
        for x in 0..size {
            let pixel = image.get_pixel(x as u32, y as u32);
            for channel in 0..3 {
                let value = pixel[channel] as f32 / max_value;
                tensor[channel * size * size + y * size + x] =
                    (value - IMAGENET_MEAN[channel]) / IMAGENET_STD[channel];
            }
        }
    }
    tensor
}

/// U2-Net outputs a single-channel map with arbitrary range. Normalize it to 0..255.
fn normalized_mask(prediction: &ndarray::ArrayViewD<'_, f32>) -> GrayImage {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for value in prediction.iter() {
        min = min.min(*value);
        max = max.max(*value);
    }
    let range = (max - min).max(1e-6);

    let mut mask = GrayImage::new(U2NET_INPUT_SIZE, U2NET_INPUT_SIZE);
    for y in 0..U2NET_INPUT_SIZE as usize {
        for x in 0..U2NET_INPUT_SIZE as usize {
            let value = ((prediction[[0, 0, y, x]] - min) / range).clamp(0.0, 1.0);
            mask.put_pixel(x as u32, y as u32, Luma([(value * 255.0).round() as u8]));
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local_fixtures() -> Option<(PathBuf, PathBuf)> {
        let model = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|root| root.join("Danva").join("models").join("u2net.onnx"))
            .filter(|path| path.exists())
            .or_else(|| {
                let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/u2net.onnx");
                path.exists().then_some(path)
            })?;
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-assets/yoshi.jpg");
        fixture.exists().then_some((model, fixture))
    }

    #[test]
    fn vectorize_generates_an_svg_without_a_model() {
        let directory = std::env::temp_dir().join("danva-ai-test-vector");
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();

        let mut image = RgbaImage::from_pixel(64, 64, image::Rgba([0, 0, 0, 0]));
        for y in 16..48 {
            for x in 16..48 {
                image.put_pixel(x, y, image::Rgba([220, 40, 40, 255]));
            }
        }
        let input = directory.join("shape.img");
        image
            .save_with_format(&input, image::ImageFormat::Png)
            .unwrap();

        let vector = vectorize(&input).unwrap();
        assert_eq!(vector.width, 64);
        assert_eq!(vector.height, 64);
        assert!(vector.svg.contains("<svg"));
        assert!(vector.svg.contains("<path"));
        assert!(vector.svg.len() < 1_000_000);

        std::fs::write(directory.join("shape.svg"), &vector.svg).unwrap();
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn remove_background_accepts_extensionless_assets_and_reuses_the_session() {
        // The U2-Net model and the Yoshi fixture are local-only and ignored by
        // git, so this test is a no-op on a fresh checkout.
        let Some((model, fixture)) = local_fixtures() else {
            return;
        };
        let directory = std::env::temp_dir().join("danva-ai-test-background");
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let input = directory.join("yoshi.img");
        std::fs::copy(&fixture, &input).unwrap();
        let output = directory.join("cutout.png");

        remove_background(&model, &input, &output).unwrap();
        let first = image::open(&output).unwrap().to_rgba8();
        assert_eq!(first.dimensions(), (735, 1027));
        assert_eq!(first.get_pixel(0, 0)[3], 0);
        assert!(first.get_pixel(367, 513)[3] > 200);

        // A second run fails if the ONNX environment is initialized twice or
        // the cached session cannot be reused.
        remove_background(&model, &input, &output).unwrap();

        let _ = std::fs::remove_dir_all(directory);
    }
}
