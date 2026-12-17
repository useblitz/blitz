//! Embed Windows version metadata.

#[cfg(windows)]
mod windows {
    use std::{env, fs, path::PathBuf};

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo provides OUT_DIR"));
        let rc = out.join("blitz-server.rc");
        fs::write(
            &rc,
            super::version_info("blitz-server", "Blitz session server"),
        )?;
        embed_resource::compile_for(rc, ["blitz-server"], embed_resource::NONE)
            .manifest_required()?;
        Ok(())
    }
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    windows::run()?;
    Ok(())
}
