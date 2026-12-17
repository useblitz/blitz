//! Render the application mark at native icon sizes.

use std::{env, fs, path::PathBuf};

use resvg::{tiny_skia, usvg};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=assets/blitz.svg");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo provides OUT_DIR"));
    let tree = usvg::Tree::from_data(include_bytes!("assets/blitz.svg"), &Default::default())?;
    let render = |size: u32| {
        let mut pixels = tiny_skia::Pixmap::new(size, size).expect("valid icon size");
        let scale = size as f32 / tree.size().width();
        let transform = tiny_skia::Transform::from_scale(scale, scale);
        resvg::render(&tree, transform, &mut pixels.as_mut());
        pixels.encode_png()
    };

    #[cfg(windows)]
    {
        use image::codecs::ico::{IcoEncoder, IcoFrame};

        let mut frames = Vec::new();
        for size in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
            frames.push(IcoFrame::with_encoded(
                render(size)?,
                size,
                size,
                image::ExtendedColorType::Rgba8,
            )?);
        }
        let icon = out.join("blitz.ico");
        IcoEncoder::new(fs::File::create(&icon)?).encode_images(&frames)?;
        // GPUI loads icon resource 1 when registering the Windows window class.
        let rc = out.join("blitz.rc");
        let path = icon.to_string_lossy().replace('\\', "/");
        let version_info = version_info("blitz", "Blitz Terminal");
        fs::write(&rc, format!("1 ICON \"{path}\"\n{version_info}"))?;
        embed_resource::compile_for(rc, ["blitz"], embed_resource::NONE).manifest_required()?;
    }
    #[cfg(not(windows))]
    fs::write(out.join("blitz.png"), render(512)?)?;
    Ok(())
}

#[cfg(windows)]
fn version_info(internal_name: &str, description: &str) -> String {
    let version = env!("CARGO_PKG_VERSION");
    let mut parts = version
        .split(['-', '+'])
        .next()
        .unwrap_or(version)
        .split('.')
        .map(|part| part.parse::<u16>().unwrap_or(0));
    let file_version = [
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    ];
    format!(
        "1 VERSIONINFO\n\
FILEVERSION {0},{1},{2},{3}\n\
PRODUCTVERSION {0},{1},{2},{3}\n\
FILEOS 0x40004\n\
FILETYPE 0x1\n\
BEGIN\n\
  BLOCK \"StringFileInfo\"\n\
  BEGIN\n\
    BLOCK \"040904b0\"\n\
    BEGIN\n\
      VALUE \"CompanyName\", \"Blitz\"\n\
      VALUE \"FileDescription\", \"{4}\"\n\
      VALUE \"FileVersion\", \"{5}\"\n\
      VALUE \"InternalName\", \"{6}\"\n\
      VALUE \"LegalCopyright\", \"Copyright (c) 2026 Moritz Maibaum\"\n\
      VALUE \"OriginalFilename\", \"{6}.exe\"\n\
      VALUE \"ProductName\", \"Blitz\"\n\
      VALUE \"ProductVersion\", \"{5}\"\n\
    END\n\
  END\n\
  BLOCK \"VarFileInfo\"\n\
  BEGIN\n\
    VALUE \"Translation\", 0x409, 1200\n\
  END\n\
END\n",
        file_version[0],
        file_version[1],
        file_version[2],
        file_version[3],
        description,
        version,
        internal_name,
    )
}
