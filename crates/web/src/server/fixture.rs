// Only linked into the Rust test harness. No test route or flag in production.
use super::*;
use tutabridge_core::backup::BackupStats;
pub fn stats() -> Value {
    json!({"ws_status":"Connected","uptime_secs":300,"started_at_ms":(now()-300)*1000,
        "mails_synced":3,"clients":[{"name":"Thunderbird","version":null,"id":1,"os":null,"folder":"INBOX","peer":"192.0.2.1:1234","connected_at_ms":(now()-240)*1000}]})
}
pub async fn sign_in(
    secret: Option<Zeroizing<String>>,
    request: mail::Challenge,
) -> Result<(), &'static str> {
    match secret.as_deref().map(String::as_str) {
        Some("decline") => {
            Err("Tuta sign-in failed. Check your credentials and network connection.")
        }
        Some("slow") => std::future::pending().await,
        Some("limit") => Err("Tuta is busy or limiting sign-ins. Wait before retrying."),
        Some("second") => {
            let (send, recv) = tokio::sync::oneshot::channel();
            request.send(send).map_err(|_| "Cancelled")?;
            if recv.await == Ok(123456) {
                Ok(())
            } else {
                Err("The code was rejected or expired. Sign in again with a fresh code.")
            }
        }
        _ => Ok(()),
    }
}
pub async fn export(
    source: &Path,
    progress: &tokio::sync::watch::Sender<Value>,
) -> Result<BackupStats, &'static str> {
    let inbox = source.join("Inbox");
    fs::create_dir(&inbox).unwrap();
    let mut stats = BackupStats {
        folders: 1,
        ..Default::default()
    };
    for n in 1..=3 {
        let eml=format!("From: Sample <sender@example.invalid>\r\nTo: demo@example.invalid\r\nSubject: Synthetic message {n}\r\n\r\nTest data only.\r\n");
        fs::write(inbox.join(format!("message-{n}.eml")), &eml).unwrap();
        stats.mails_written += 1;
        stats.from_cache += 1;
        stats.bytes += eml.len() as u64;
        progress.send_replace(json!({"folder":"Inbox","done":n,"total":3}));
        tokio::time::sleep(Duration::from_millis(450)).await;
    }
    Ok(stats)
}

pub fn activity(tx: broadcast::Sender<Option<Value>>) {
    tokio::spawn(async move {
        for event in [
            json!({"kind":"synced","client":1,"folder":"INBOX","messages":3}),
            json!({"kind":"new_mail","folder":"INBOX"}),
            json!({"kind":"marked_read","client":1,"count":1,"read":true}),
        ] {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let _ = tx.send(Some(event));
        }
    });
}
