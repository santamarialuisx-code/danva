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
    // Assets are content-addressed with a generic `.img` extension, so detect
    // the real format from the file contents instead of trusting the suffix.
    let source = image::ImageReader::open(input_path)
        .with_context(|| format!("No se pudo abrir {}", input_path.display()))?
        .with_guessed_format()
        .with_context(|| format!("No se pudo detectar el formato de {}", input_path.display()))?
        .decode()
        .with_context(|| format!("No se pudo decodificar {}", input_path.display()))?
        .to_rgba8();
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
