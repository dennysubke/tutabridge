#[cfg(target_os = "linux")]
mod server;

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    server::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Use the Linux image for the web service.");
}
