use std::path::PathBuf;
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let model = args
        .next()
        .map(PathBuf::from)
        .or_else(default_model_path)
        .expect("No model path");
    let input = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("test-assets/yoshi.jpg"));
    let output = args.next().map(PathBuf::from).unwrap_or_else(|| {
        std::env::temp_dir()
            .join("opencode")
            .join("yoshi-cutout.png")
    });

    println!("model={}", model.display());
    println!("input={}", input.display());
    println!("output={}", output.display());
    let start = Instant::now();
    danva_ai::remove_background(&model, &input, &output)?;
    println!("done in {:?}", start.elapsed());
    Ok(())
}

fn default_model_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|root| {
        PathBuf::from(root)
            .join("Danva")
            .join("models")
            .join("u2net.onnx")
    })
}
