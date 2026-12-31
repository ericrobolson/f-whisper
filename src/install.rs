use crate::{Config, Error, Result};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::{NamedTempFile, TempDir};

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

fn run(command: &mut Command) -> Result<()> {
    let tool = command.get_program().to_string_lossy().into_owned();
    let result = command
        .stdout(Stdio::null())
        .output()
        .map_err(|e| Error::Install(format!("cannot run {tool}: {e}")))?;
    if !result.status.success() {
        return Err(Error::Install(format!(
            "{tool} failed ({}): {}",
            result.status,
            String::from_utf8_lossy(&result.stderr).trim()
        )));
    }
    Ok(())
}

fn download(dir: &Path, url: &str, expected: &str) -> Result<NamedTempFile> {
    let mut tmp = NamedTempFile::new_in(dir)?;
    run(Command::new("curl")
        .args([
            "-q",
            "--proto",
            "=https",
            "-fsSL",
            "--retry",
            "2",
            "--connect-timeout",
            "20",
            "-o",
        ])
        .arg(tmp.path())
        .arg(url))?;
    let mut hash = Sha256::new();
    io::copy(&mut tmp, &mut hash)?;
    if format!("{:x}", hash.finalize()) != expected {
        return Err(Error::Install(format!("SHA-256 mismatch for {url}")));
    }
    Ok(tmp)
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
        )))?;
    run(Command::new("cmake").arg("--build").arg(&build).args([
        "--target",
        "whisper-server",
        "--config",
        "Release",
        "--parallel",
        "4",
    ]))?;
    Ok(build.join("bin/whisper-server"))
}

fn build_server(root: &Path, target: &Path) -> Result<()> {
    let work = TempDir::new_in(root)?;
    let archive = download(
        root,
        &format!("https://codeload.github.com/ggml-org/whisper.cpp/tar.gz/refs/tags/{VERSION}"),
        SOURCE_HASH,
    )?;
    run(Command::new("tar")
        .arg("-xzf")
        .arg(archive.path())
        .arg("-C")
        .arg(work.path())
        .arg("--strip-components=1"))?;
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

fn existing(file: &Path) -> Result<PathBuf> {
    if !file.is_file() {
        return Err(Error::Install(format!("missing file {}", file.display())));
    }
    Ok(file.canonicalize()?)
}

/// Prepare the executable and model without starting a server or microphone.
/// Returns the absolute executable and model paths.
pub fn install(config: &Config) -> Result<(PathBuf, PathBuf)> {
    let server = config.server_path.as_deref().map(existing).transpose()?;
    let model = config.model_path.as_deref().map(existing).transpose()?;
    if let (Some(s), Some(m)) = (&server, &model) {
        return Ok((s.clone(), m.clone()));
    }
    let hash = if model.is_none() {
        Some(checksum(&config.model)?)
    } else {
        None
    };
    let root = config
        .root
        .clone()
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join("local-models")))
        .ok_or_else(|| Error::Install("set HOME or Config.root".into()))?;
    fs::create_dir_all(&root)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(".f-whisper.lock"))?;
    lock.lock()?;
    let server = server.unwrap_or_else(|| {
        root.join("whisper.cpp")
            .join(VERSION)
            .join("bin/whisper-server")
    });
    if !server.is_file() {
        build_server(&root, &server)?
    }
    let filename = format!("ggml-{}.bin", config.model);
    let model = model.unwrap_or_else(|| root.join("whisper-models").join(&filename));
    if let Some(hash) = hash
        && !model.is_file()
    {
        fs::create_dir_all(root.join("whisper-models"))?;
        let url = format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{filename}");
        download(&root, &url, hash)?
            .persist(&model)
            .map_err(|e| e.error)?;
    }
    Ok((existing(&server)?, existing(&model)?))
}
