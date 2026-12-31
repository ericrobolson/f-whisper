use f_whisper::{Config, blocking::Client};

fn main() -> f_whisper::Result<()> {
    let mut client = Client::new(Config::default())?;
    let result = if let Some(file) = std::env::args_os().nth(1) {
        client.transcribe_file(file)?
    } else {
        client.start_recording()?;
        eprintln!("Recording for five seconds...");
        std::thread::sleep(std::time::Duration::from_secs(5));
        client.stop_recording()?
    };
    println!("{}", result.text.trim());
    client.shutdown()
}
