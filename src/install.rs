use crate::{Config, Error, Result};
use f_core::{
    artifacts::{Store, download, existing},
    process::run,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

fn install_error(err: std::io::Error) -> Error {
    Error::Install(err.to_string())
}

const VERSION: &str = "v1.9.6";
const SOURCE_HASH: &str = "7ab15dc88022d2425ad94dcffd8abbf1b6d7018089b4e48d6b40780738e0b445";

fn checksum(name: &str) -> Result<&'static str> {
    match name {
        "base" => Ok("60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"),
        "base.en" => Ok("a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002"),
        "large-v1" => Ok("7d99f41a10525d0206bddadd86760181fa920438b6b33237e3118ff6c83bb53d"),
        "large-v2" => Ok("9a423fe4d40c82774b6af34115b8b935f34152246eb19e80e376071d3f999487"),
        "large-v3-turbo" => Ok("1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69"),
        "large-v3" => Ok("64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2"),
        "medium" => Ok("6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208"),
        "medium.en" => Ok("cc37e93478338ec7700281a7ac30a10128929eb8f427dda2e865faa8f6da4356"),
        "small" => Ok("1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b"),
        "small.en" => Ok("c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d"),
        "tiny" => Ok("be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21"),
        "tiny.en" => Ok("921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f"),
        _ => Err(Error::Install(format!(
            "unknown model {name}, supply a local model_path or a supported name"
        ))),
    }
}

fn build(source: &Path, backend: &str) -> Result<PathBuf> {
    let build = source.join(format!("build-{backend}"));
    run(Command::new("cmake")
        .arg("-S")
        .arg(source)
        .arg("-B")
        .arg(&build)
        .args([
            "-DCMAKE_BUILD_TYPE=Release",
            "-DBUILD_SHARED_LIBS=OFF",
            "-DWHISPER_BUILD_TESTS=OFF",
            "-DWHISPER_BUILD_SERVER=ON",
        ])
        .arg(format!(
            "-DGGML_CUDA={}",
            if backend == "cuda" { "ON" } else { "OFF" }
        ))
        .arg(format!(
            "-DGGML_METAL={}",
            if backend == "metal" { "ON" } else { "OFF" }
        )))
    .map_err(install_error)?;
    run(Command::new("cmake").arg("--build").arg(&build).args([
        "--target",
        "whisper-server",
        "--config",
        "Release",
        "--parallel",
        "4",
    ]))
    .map_err(install_error)?;
    Ok(build.join("bin/whisper-server"))
}

fn build_server(root: &Path, target: &Path) -> Result<()> {
    let work = TempDir::new_in(root)?;
    let archive = download(
        root,
        &format!("https://codeload.github.com/ggml-org/whisper.cpp/tar.gz/refs/tags/{VERSION}"),
        SOURCE_HASH,
    )
    .map_err(install_error)?;
    run(Command::new("tar")
        .arg("-xzf")
        .arg(archive.path())
        .arg("-C")
        .arg(work.path())
        .arg("--strip-components=1"))
    .map_err(install_error)?;
    let backend = if cfg!(target_os = "macos") {
        "metal"
    } else if Command::new("nvcc")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
        && Command::new("nvidia-smi")
            .arg("-L")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        "cuda"
    } else {
        "cpu"
    };
    let binary = match build(work.path(), backend) {
        Err(first) if backend != "cpu" => build(work.path(), "cpu").map_err(|second| {
            Error::Install(format!("{backend}: {first}\nCPU fallback: {second}"))
        })?,
        result => result?,
    };
    fs::create_dir_all(target.parent().unwrap())?;
    fs::rename(binary, target)?;
    Ok(())
}

/// Prepare the executable and model without starting a server or microphone.
/// Returns the absolute executable and model paths.
pub fn install(config: &Config) -> Result<(PathBuf, PathBuf)> {
    let server = config
        .server_path
        .as_deref()
        .map(existing)
        .transpose()
        .map_err(install_error)?;
    let model = config
        .model_path
        .as_deref()
        .map(existing)
        .transpose()
        .map_err(install_error)?;
    if let (Some(s), Some(m)) = (&server, &model) {
        return Ok((s.clone(), m.clone()));
    }
    enum Model {
        Local(PathBuf),
        Managed(&'static str),
    }
    let model = match model {
        Some(path) => Model::Local(path),
        None => Model::Managed(checksum(&config.model)?),
    };
    let store = Store::lock(config.root.as_deref(), "f-whisper")?;
    let root = store.root();
    let server = server.unwrap_or_else(|| {
        root.join("whisper.cpp")
            .join(VERSION)
            .join("bin/whisper-server")
    });
    if !server.is_file() {
        build_server(root, &server)?
    }
    let model = match model {
        Model::Local(path) => path,
        Model::Managed(hash) => {
            let filename = format!("ggml-{}.bin", config.model);
            let url =
                format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{filename}");
            store
                .ensure(&Path::new("whisper-models").join(filename), &url, hash)
                .map_err(install_error)?
        }
    };
    Ok((existing(&server).map_err(install_error)?, model))
}
