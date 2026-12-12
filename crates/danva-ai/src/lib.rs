//! Local inference helpers for Danva.
//!
//! The first model is U2-Net, a background-removal network that uses standard
//! convolution ops (unlike BiRefNet's DeformConv) and therefore works with
//! DirectML/CPU ONNX Runtime builds.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result};
use image::imageops::FilterType;
use image::{GrayImage, Luma, RgbImage, RgbaImage};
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
/// Real-ESRGAN is trained as a 4× model. Tiles are fixed so DirectML can
/// specialize the graph once, and overlap avoids seams between tiles.
pub const UPSCALE_TILE: u32 = 192;
const UPSCALE_OVERLAP: u32 = 16;
const UPSCALE_CORE: u32 = UPSCALE_TILE - UPSCALE_OVERLAP * 2;
pub const MAX_UPSCALE_PIXELS: u64 = 32_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorImage {
    pub svg: String,
    pub width: u32,
    pub height: u32,
}

/// ONNX Runtime allows a single environment per process, and loading the
/// models takes a while, so keep one environment and one session per model.
struct LoadedModel {
    input_name: String,
    session: Session,
}

struct Engine {
    _environment: Environment,
    models: HashMap<PathBuf, LoadedModel>,
}

static ENGINE: OnceLock<Mutex<Option<Engine>>> = OnceLock::new();

#[derive(Clone, Copy, Default)]
struct ModelLoadOptions {
    directml: bool,
    fixed_size: Option<(u32, u32)>,
}

/// Run U2-Net on an image and save an RGBA PNG with the background removed.
pub fn remove_background(model_path: &Path, input_path: &Path, output_path: &Path) -> Result<()> {
    let source = open_rgba(input_path)?;
    let cutout = remove_background_rgba(model_path, source)?;
    cutout
        .save(output_path)
        .with_context(|| format!("No se pudo guardar {}", output_path.display()))?;
    Ok(())
}

/// Run U2-Net on an in-memory image and return a cutout with real alpha.
pub fn remove_background_rgba(model_path: &Path, source: RgbaImage) -> Result<RgbaImage> {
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
    Ok(cutout)
}

/// Trace a raster asset into SVG with VTracer. This is model-free and CPU-only.
pub fn vectorize(input_path: &Path) -> Result<VectorImage> {
    vectorize_rgba(open_rgba(input_path)?)
}

/// Trace an in-memory image into SVG.
pub fn vectorize_rgba(mut source: RgbaImage) -> Result<VectorImage> {
    let (width, height) = source.dimensions();
    if width == 0 || height == 0 {
        anyhow::bail!("La imagen no tiene dimensiones válidas");
    }

    let longest = width.max(height);
    if longest > MAX_VECTOR_DIMENSION {
        let scale = MAX_VECTOR_DIMENSION as f32 / longest as f32;
        let width = ((width as f32 * scale).round() as u32).max(1);
        let height = ((height as f32 * scale).round() as u32).max(1);
        source = image::imageops::resize(&source, width, height, FilterType::Lanczos3);
    }

    // VTracer only treats alpha == 0 as background. U2-Net leaves a soft
    // matte around cutouts; if it is snapped naively, its bright blended edge
    // becomes an opaque white fringe. Do this *after* any resize, otherwise
    // Lanczos reintroduces a soft alpha edge.
    if source.pixels().any(|pixel| pixel[3] < 255) {
        clean_alpha_for_vectorization(&mut source)?;
    }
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

/// Upscale a raster asset with Real-ESRGAN. The model always produces 4×; if
/// `target_scale` is lower, the 4× result is downscaled with Lanczos.
///
/// Processing is tiled with overlap to keep memory bounded and to let DirectML
/// reuse a single specialized 192×192 graph.
pub fn upscale(
    model_path: &Path,
    input_path: &Path,
    target_scale: f32,
    progress: impl Fn(f32) + Send,
) -> Result<RgbaImage> {
    let source = open_rgba(input_path)?;
    let (width, height) = source.dimensions();
    if width == 0 || height == 0 {
        anyhow::bail!("La imagen no tiene dimensiones válidas");
    }
    let target_scale = target_scale.clamp(1.0, 4.0);
    let out4_width = width * 4;
    let out4_height = height * 4;
    if u64::from(out4_width) * u64::from(out4_height) > MAX_UPSCALE_PIXELS {
        anyhow::bail!(
            "La imagen es demasiado grande para upscale por IA (máximo {} megapíxeles de salida 4×)",
            MAX_UPSCALE_PIXELS / 1_000_000
        );
    }

    let tile = UPSCALE_TILE;
    let core = UPSCALE_CORE;
    let overlap = UPSCALE_OVERLAP;
    let columns = width.div_ceil(core);
    let rows = height.div_ceil(core);
    let tile_count = u64::from(columns) * u64::from(rows);
    let mut rgb4 = vec![0u8; (out4_width * out4_height * 3) as usize];
    let tile_size = tile as usize;

    for tile_y in 0..rows {
        for tile_x in 0..columns {
            let core_x = tile_x * core;
            let core_y = tile_y * core;
            let core_width = (width - core_x).min(core);
            let core_height = (height - core_y).min(core);
            let origin_x = core_x as i32 - overlap as i32;
            let origin_y = core_y as i32 - overlap as i32;

            let mut patch = vec![0f32; 3 * tile_size * tile_size];
            for y in 0..tile {
                let source_y = (origin_y + y as i32).clamp(0, height as i32 - 1) as u32;
                for x in 0..tile {
                    let source_x = (origin_x + x as i32).clamp(0, width as i32 - 1) as u32;
                    let pixel = source.get_pixel(source_x, source_y);
                    for channel in 0..3 {
                        patch[channel * tile_size * tile_size
                            + y as usize * tile_size
                            + x as usize] = pixel[channel] as f32 / 255.0;
                    }
                }
            }

            with_model(
                model_path,
                ModelLoadOptions {
                    directml: true,
                    fixed_size: Some((tile, tile)),
                },
                |model| {
                    let input_name = model.input_name.clone();
                    let input = Tensor::from_array((
                        [1usize, 3, tile_size, tile_size],
                        std::mem::take(&mut patch),
                    ))
                    .context("No se pudo crear el tensor de upscale")?;
                    let outputs = model
                        .session
                        .run(ort::inputs![input_name.as_str() => input])
                        .context("Falló la inferencia de Real-ESRGAN")?;
                    let prediction = outputs[0]
                        .try_extract_array::<f32>()
                        .context("La salida de Real-ESRGAN no es un tensor f32")?;
                    let shape = prediction.shape();
                    if shape.len() != 4 || shape[1] != 3 {
                        anyhow::bail!("La salida de Real-ESRGAN tiene una forma inesperada");
                    }
                    let prediction_height = shape[2];
                    let prediction_width = shape[3];
                    let offset_x = (core_x as i32 - origin_x) as usize * 4;
                    let offset_y = (core_y as i32 - origin_y) as usize * 4;
                    let copy_width = core_width as usize * 4;
                    let copy_height = core_height as usize * 4;
                    if offset_x + copy_width > prediction_width
                        || offset_y + copy_height > prediction_height
                    {
                        anyhow::bail!("La salida de Real-ESRGAN no cubre el mosaico");
                    }

                    for y in 0..copy_height {
                        let output_y = core_y as usize * 4 + y;
                        let prediction_y = offset_y + y;
                        for x in 0..copy_width {
                            let output_x = core_x as usize * 4 + x;
                            let prediction_x = offset_x + x;
                            let destination = (output_y * out4_width as usize + output_x) * 3;
                            for channel in 0..3 {
                                let value = prediction[[0, channel, prediction_y, prediction_x]]
                                    .clamp(0.0, 1.0);
                                rgb4[destination + channel] = (value * 255.0).round() as u8;
                            }
                        }
                    }
                    Ok(())
                },
            )?;

            let done = (tile_y * columns + tile_x + 1) as f32 / tile_count as f32;
            progress(done);
        }
    }

    let alpha_source = GrayImage::from_fn(width, height, |x, y| Luma([source.get_pixel(x, y)[3]]));
    let alpha4 =
        image::imageops::resize(&alpha_source, out4_width, out4_height, FilterType::Lanczos3);
    let target_width = ((width as f32 * target_scale).round() as u32).max(1);
    let target_height = ((height as f32 * target_scale).round() as u32).max(1);
    let rgb4 = RgbImage::from_raw(out4_width, out4_height, rgb4)
        .ok_or_else(|| anyhow::anyhow!("No se pudo construir la imagen escalada"))?;

    let (rgb, alpha) = if target_scale >= 3.999 {
        (rgb4, alpha4)
    } else {
        (
            image::imageops::resize(&rgb4, target_width, target_height, FilterType::Lanczos3),
            image::imageops::resize(&alpha4, target_width, target_height, FilterType::Lanczos3),
        )
    };

    let mut output = RgbaImage::new(target_width, target_height);
    for (pixel, (rgb, alpha)) in output.pixels_mut().zip(rgb.pixels().zip(alpha.pixels())) {
        pixel.0 = [rgb[0], rgb[1], rgb[2], alpha[0]];
    }
    progress(1.0);
    Ok(output)
}

fn clean_alpha_for_vectorization(image: &mut RgbaImage) -> Result<()> {
    let (width, height) = image.dimensions();
    let width_usize = width as usize;
    let mut mask: Vec<bool> = image.pixels().map(|pixel| pixel[3] >= 128).collect();
    if !mask.iter().any(|&opaque| opaque) {
        anyhow::bail!("La imagen no tiene contenido visible para vectorizar");
    }

    // Shrink the silhouette just enough to discard the anti-aliased matte.
    let radius = (width.max(height) / 1024).clamp(1, 4);
    for _ in 0..radius {
        let previous = mask.clone();
        for y in 0..height as usize {
            for x in 0..width_usize {
                let index = y * width_usize + x;
                if !previous[index] {
                    continue;
                }
                let keep = (0..3).all(|dy| {
                    (0..3).all(|dx| {
                        let nx = x as i32 + dx - 1;
                        let ny = y as i32 + dy - 1;
                        nx >= 0
                            && ny >= 0
                            && nx < width as i32
                            && ny < height as i32
                            && previous[ny as usize * width_usize + nx as usize]
                    })
                });
                mask[index] = keep;
            }
        }
    }

    for (pixel, opaque) in image.pixels_mut().zip(mask) {
        pixel[3] = if opaque { 255 } else { 0 };
    }
    Ok(())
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

fn with_model<T>(
    model_path: &Path,
    options: ModelLoadOptions,
    run: impl FnOnce(&mut LoadedModel) -> Result<T>,
) -> Result<T> {
    let lock = ENGINE.get_or_init(|| Mutex::new(None));
    let mut guard = lock
        .lock()
        .map_err(|_| anyhow::anyhow!("El motor de IA quedó bloqueado"))?;
    if guard.is_none() {
        let environment = ort::init()
            .with_name("danva")
            .build()
            .context("No se pudo iniciar ONNX Runtime")?;
        *guard = Some(Engine {
            _environment: environment,
            models: HashMap::new(),
        });
    }

    let engine = guard.as_mut().expect("engine initialized above");
    if !engine.models.contains_key(model_path) {
        let session = create_session(&engine._environment, model_path, options)?;
        let input_name = session
            .inputs()
            .first()
            .context("El modelo no declara entradas")?
            .name()
            .to_string();
        engine.models.insert(
            model_path.to_path_buf(),
            LoadedModel {
                input_name,
                session,
            },
        );
    }

    run(engine
        .models
        .get_mut(model_path)
        .expect("model inserted above"))
}

fn create_session(
    environment: &Environment,
    model_path: &Path,
    options: ModelLoadOptions,
) -> Result<Session> {
    let cpu_session = || -> Result<Session> {
        Session::builder(environment)
            .map_err(|error| {
                anyhow::anyhow!("No se pudo crear la sesión de ONNX Runtime: {error}")
            })?
            .commit_from_file(model_path)
            .with_context(|| format!("No se pudo cargar el modelo {}", model_path.display()))
    };

    if !options.directml {
        return cpu_session();
    }

    let directml_session = (|| -> Result<Session> {
        let mut builder = Session::builder(environment)
            .map_err(|error| {
                anyhow::anyhow!("No se pudo crear la sesión de ONNX Runtime: {error}")
            })?
            .with_execution_providers([ort::ep::DirectML::default().build()])
            .map_err(|error| anyhow::anyhow!("DirectML no está disponible: {error}"))?;
        if let Some((width, height)) = options.fixed_size {
            builder = builder
                .with_dimension_override("height", i64::from(height))
                .map_err(|error| anyhow::anyhow!("No se pudo fijar la altura: {error}"))?
                .with_dimension_override("width", i64::from(width))
                .map_err(|error| anyhow::anyhow!("No se pudo fijar el ancho: {error}"))?;
        }
        builder
            .commit_from_file(model_path)
            .with_context(|| format!("No se pudo cargar el modelo {}", model_path.display()))
    })();

    match directml_session {
        Ok(session) => Ok(session),
        Err(error) => {
            eprintln!("DirectML no disponible para este modelo; usando CPU: {error:#}");
            cpu_session()
        }
    }
}

fn run_mask(model_path: &Path, tensor_data: Vec<f32>) -> Result<GrayImage> {
    with_model(model_path, ModelLoadOptions::default(), |model| {
        let input_name = model.input_name.clone();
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

        let outputs = model
            .session
            .run(ort::inputs![input_name.as_str() => input])
            .context("Falló la inferencia de U2-Net")?;
        let prediction = outputs[0]
            .try_extract_array::<f32>()
            .context("La salida del modelo no es un tensor f32")?;

        Ok(normalized_mask(&prediction))
    })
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
    fn vectorize_discards_the_soft_matte_halo() {
        let mut image = RgbaImage::from_pixel(64, 64, image::Rgba([255, 255, 255, 0]));
        for y in 20..44 {
            for x in 20..44 {
                image.put_pixel(x, y, image::Rgba([220, 20, 20, 255]));
            }
        }
        // Simulate the soft white fringe left by background removal.
        for y in 19..45 {
            for x in 19..45 {
                if x == 19 || x == 44 || y == 19 || y == 44 {
                    image.put_pixel(x, y, image::Rgba([255, 255, 255, 220]));
                }
            }
        }

        let vector = vectorize_rgba(image).unwrap();
        let upper = vector.svg.to_ascii_uppercase();
        assert!(!upper.contains("#FFFFFF"));
        assert!(!upper.contains("#FEFEFE"));
        assert!(vector.svg.match_indices("<path").count() < 10);
    }

    #[test]
    fn upscale_uses_the_local_realesrgan_model() {
        let Some(model) = realesrgan_model() else {
            return;
        };
        let directory = std::env::temp_dir().join("danva-ai-test-upscale");
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();

        let image = RgbaImage::from_pixel(32, 32, image::Rgba([220, 30, 20, 255]));
        let input = directory.join("red.img");
        image
            .save_with_format(&input, image::ImageFormat::Png)
            .unwrap();

        let output = upscale(&model, &input, 2.0, |_| {}).unwrap();
        assert_eq!(output.dimensions(), (64, 64));
        let pixel = output.get_pixel(32, 32);
        assert!(pixel[0] > 200);
        assert!(pixel[1] < 40);
        assert_eq!(pixel[3], 255);

        let _ = std::fs::remove_dir_all(directory);
    }

    fn realesrgan_model() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|root| {
                root.join("Danva")
                    .join("models")
                    .join("realesrgan-x4plus.onnx")
            })
            .filter(|path| path.exists())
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
