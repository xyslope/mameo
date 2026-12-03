use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::imageops::{overlay, FilterType};
use image::{ExtendedColorType, RgbaImage};
use std::{env, error::Error, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    const SOURCE: &str = "mameo_icon.png";
    println!("cargo:rerun-if-changed={SOURCE}");

    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    // Crop the white border while keeping the whiskers and ground marks.
    let artwork = image::open(SOURCE)?.crop_imm(340, 228, 860, 600);
    let mut frames = Vec::new();
    for size in [16, 24, 32, 48, 64, 256] {
        let resized = artwork
            .resize(size, size, FilterType::Lanczos3)
            .into_rgba8();
        let mut square = RgbaImage::new(size, size);
        overlay(
            &mut square,
            &resized,
            i64::from((size - resized.width()) / 2),
            i64::from((size - resized.height()) / 2),
        );
        if size == 32 {
            fs::write(output.join("mameo-icon.rgba"), square.as_raw())?;
        }
        frames.push(IcoFrame::as_png(
            square.as_raw(),
            size,
            size,
            ExtendedColorType::Rgba8,
        )?);
    }

    if env::var("CARGO_CFG_TARGET_OS")? == "windows" {
        let icon = output.join("mameo.ico");
        IcoEncoder::new(fs::File::create(&icon)?).encode_images(&frames)?;
        winresource::WindowsResource::new()
            .set_icon(icon.to_str().expect("Unicode icon path"))
            .compile()?;
    }
    Ok(())
}
