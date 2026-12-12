//! Local inference helpers for Danva.
//!
//! The first model is U2-Net, a background-removal network that uses standard
//! convolution ops (unlike BiRefNet's DeformConv) and therefore works with
//! DirectML/CPU ONNX Runtime builds.

use std::path::Path;

use anyhow::{Context, Result};
use image::imageops::FilterType;
use image::{GrayImage, Luma, RgbaImage};
use ort::session::Session;
use ort::value::Tensor;

pub const U2NET_INPUT_SIZE: u32 = 320;
const IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];

/// Run U2-Net on an image and save an RGBA PNG with the background removed.
pub fn remove_background(model_path: &Path, input_path: &Path, output_path: &Path) -> Result<()> {
    let source = image::open(input_path)
        .with_context(|| format!("No se pudo abrir {}", input_path.display()))?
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

    let environment = ort::init()
        .build()
        .context("No se pudo iniciar ONNX Runtime")?;
    let mut session = Session::builder(&environment)
        .context("No se pudo crear la sesión de ONNX Runtime")?
        .commit_from_file(model_path)
        .with_context(|| format!("No se pudo cargar el modelo {}", model_path.display()))?;

    let input_name = session
        .inputs()
        .first()
        .context("El modelo no declara entradas")?
        .name()
        .to_string();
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

    let outputs = session
        .run(ort::inputs![input_name.as_str() => input])
        .context("Falló la inferencia de U2-Net")?;
    let prediction = outputs[0]
        .try_extract_array::<f32>()
        .context("La salida del modelo no es un tensor f32")?;

    let mask = normalized_mask(&prediction);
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
