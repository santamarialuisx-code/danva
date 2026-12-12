//! Local AI model catalog and downloads.

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};

pub struct ModelInfo {
    pub name: &'static str,
    pub task: &'static str,
    pub file_name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub license: &'static str,
}

pub const U2NET: ModelInfo = ModelInfo {
    name: "U2-Net",
    task: "Quitar fondo",
    file_name: "u2net.onnx",
    url: "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2net.onnx",
    size: 175_997_641,
    sha256: "8D10D2F3BB75AE3B6D527C77944FC5E7DCD94B29809D47A739A7A728A912B491",
    license: "Apache-2.0",
};

pub const REALESRGAN: ModelInfo = ModelInfo {
    name: "Real-ESRGAN x4plus",
    task: "Subir resolución",
    file_name: "realesrgan-x4plus.onnx",
    url: "https://huggingface.co/julienkay/Real-ESRGAN-onnx/resolve/main/onnx/RealESRGAN_x4plus.onnx",
    size: 33_732_421,
    sha256: "249541812CD304F157C230E5019E2710C3AE91204E7F5BB292CD792B4A44CD0D",
    license: "BSD-3-Clause",
};

pub fn models_directory() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|root| PathBuf::from(root).join("Danva").join("models"))
}

pub fn model_path(model: &ModelInfo) -> Option<PathBuf> {
    models_directory().map(|directory| directory.join(model.file_name))
}

pub fn is_installed(model: &ModelInfo) -> bool {
    model_path(model)
        .and_then(|path| fs::metadata(path).ok())
        .is_some_and(|metadata| metadata.len() == model.size)
}

/// Download a model to disk, reporting progress in bytes.
pub fn download_model(
    model: &'static ModelInfo,
    progress: impl Fn(u64) + Send + 'static,
) -> Result<(), String> {
    let directory = models_directory().ok_or("No se encontró LOCALAPPDATA")?;
    fs::create_dir_all(&directory)
        .map_err(|error| format!("No se pudo crear {}: {error}", directory.display()))?;
    let final_path = directory.join(model.file_name);
    if final_path.exists() {
        if verify_model(&final_path, model)? {
            return Ok(());
        }
        let _ = fs::remove_file(&final_path);
    }

    let temporary = directory.join(format!("{}.part", model.file_name));
    let _ = fs::remove_file(&temporary);
    let mut child = Command::new("curl.exe")
        .arg("-L")
        .arg("--fail")
        .arg("--silent")
        .arg("--show-error")
        .arg("-o")
        .arg(&temporary)
        .arg(model.url)
        .spawn()
        .map_err(|error| format!("No se pudo iniciar curl: {error}"))?;

    loop {
        if let Ok(metadata) = fs::metadata(&temporary) {
            progress(metadata.len());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    let _ = fs::remove_file(&temporary);
                    return Err(format!("La descarga falló con {status}"));
                }
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(200)),
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                return Err(format!("No se pudo esperar a curl: {error}"));
            }
        }
    }

    if !verify_model(&temporary, model)? {
        let _ = fs::remove_file(&temporary);
        return Err("El modelo descargado no coincide con el hash esperado".to_string());
    }
    progress(model.size);
    fs::rename(&temporary, &final_path)
        .map_err(|error| format!("No se pudo mover el modelo: {error}"))?;
    Ok(())
}

fn verify_model(path: &std::path::Path, model: &ModelInfo) -> Result<bool, String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("No se pudo leer {}: {error}", path.display()))?;
    if metadata.len() != model.size {
        return Ok(false);
    }
    let mut file = fs::File::open(path)
        .map_err(|error| format!("No se pudo abrir {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("No se pudo leer el modelo: {error}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual = format!("{:X}", hasher.finalize());
    Ok(actual == model.sha256)
}
