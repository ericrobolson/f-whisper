use f_whisper::{Client, Config};

#[tokio::main]
async fn main() -> f_whisper::Result<()> {
    let mut client = Client::new(Config::default()).await?;
    let result = if let Some(file) = std::env::args_os().nth(1) {
        client.transcribe_file(file).await?
    } else {
        client.start_recording().await?;
        eprintln!("Recording for five seconds...");
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        client.stop_recording().await?
    };
    println!("{}", result.text.trim());
    client.shutdown().await
}
