#![cfg(any(feature = "sync", feature = "async"))]
use f_whisper::{Config, Error, install};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn config(dir: &Path) -> Config {
    let model = dir.join("model");
    fs::write(&model, "").unwrap();
    Config {
        model_path: Some(model),
        server_path: Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/server.py")),
        ..Default::default()
    }
}

#[test]
fn cached_assets_are_reused() {
    let dir = tempfile::tempdir().unwrap();
    let server = dir.path().join("whisper.cpp/v1.9.6/bin/whisper-server");
    let model = dir.path().join("whisper-models/ggml-base.en.bin");
    for asset in [&server, &model] {
        fs::create_dir_all(asset.parent().unwrap()).unwrap();
        fs::write(asset, "cached").unwrap();
    }
    let mut cfg = Config {
        root: Some(dir.path().into()),
        ..Default::default()
    };
    assert_eq!(
        install(&cfg).unwrap(),
        (
            server.canonicalize().unwrap(),
            model.canonicalize().unwrap()
        )
    );
    cfg.model = "../bad".into();
    assert!(matches!(install(&cfg), Err(Error::Install(_))));
}

#[cfg(feature = "sync")]
#[test]
fn blocking_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path());
    let mut c = f_whisper::blocking::Client::new(cfg.clone()).unwrap();
    let socket = PathBuf::from(fs::read_to_string(dir.path().join("model.socket")).unwrap());
    assert!(socket.exists());
    assert!(!c.is_recording());
    assert!(matches!(c.stop_recording(), Err(Error::NotRecording)));
    assert!(matches!(c.cancel_recording(), Err(Error::NotRecording)));
    assert_eq!(
        c.transcribe_bytes(b"wav".to_vec()).unwrap().text,
        "test transcript"
    );
    assert!(matches!(
        c.transcribe_bytes(b"invalid-audio".to_vec()),
        Err(Error::Http(_))
    ));
    assert_eq!(
        c.transcribe_file(cfg.model_path.unwrap()).unwrap().text,
        "test transcript"
    );
    drop(c);
    assert!(!socket.exists());
}

#[cfg(feature = "sync")]
#[test]
fn failed_server_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path());
    cfg.server_path = Some("/usr/bin/false".into());
    assert!(matches!(
        f_whisper::blocking::Client::new(cfg),
        Err(Error::Server(_))
    ));
}

#[cfg(feature = "async")]
#[tokio::test]
async fn async_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(dir.path());
    let mut c = f_whisper::Client::new(cfg).await.unwrap();
    let socket = PathBuf::from(fs::read_to_string(dir.path().join("model.socket")).unwrap());
    assert!(socket.exists());
    assert!(!c.is_recording());
    assert!(matches!(c.stop_recording().await, Err(Error::NotRecording)));
    assert!(matches!(
        c.cancel_recording().await,
        Err(Error::NotRecording)
    ));
    assert_eq!(
        c.transcribe_bytes(b"test".to_vec()).await.unwrap().text,
        "test transcript"
    );
    assert!(matches!(
        c.transcribe_bytes(b"invalid-audio".to_vec()).await,
        Err(Error::Http(_))
    ));
    c.shutdown().await.unwrap();
    assert!(!socket.exists());
}
