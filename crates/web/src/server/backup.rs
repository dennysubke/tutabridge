use super::*;
use std::{
    ffi::CString,
    io,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
};
use tokio_util::io::ReaderStream;
use tutabridge_core::backup::{self, BackupStats};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const RESERVE: u64 = 256 * 1024 * 1024;
const TTL: u64 = 900;
const FAILED: &str = "Export stopped. Check storage and the Tuta connection, then try again.";

#[derive(Default)]
pub struct Export {
    pub busy: bool,
    owner: String,
    progress: Value,
    result: Value,
    expires: u64,
    error: Option<&'static str>,
}
impl Export {
    pub fn view(&self, sid: &str) -> Value {
        if self.owner != sid {
            return json!({"busy":self.busy});
        }
        json!({"busy":self.busy,"progress":self.progress,"result":self.result,"error":self.error,"expires":self.expires})
    }
    pub fn expire(&mut self, root: &Path) -> bool {
        if self.expires != 0 && now() >= self.expires && clear(root).is_ok() {
            *self = Self::default();
            return true;
        }
        false
    }
}
pub fn clear(root: &Path) -> io::Result<()> {
    let dir = root.join("exports");
    if dir.try_exists()? {
        if dir.is_symlink() {
            return Err(io::Error::other("Invalid export directory"));
        }
        fs::remove_dir_all(dir)?;
    }
    Ok(())
}
fn space(dir: &Path, bytes: u64) -> Result<(), String> {
    let s = CString::new(dir.as_os_str().as_bytes()).map_err(|_| FAILED)?;
    let mut stat = std::mem::MaybeUninit::uninit();
    // statvfs initializes the output only on success.
    if unsafe { libc::statvfs(s.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(FAILED.into());
    }
    let stat = unsafe { stat.assume_init() };
    let free = stat.f_bavail.saturating_mul(stat.f_frsize);
    if free < RESERVE.saturating_add(bytes) {
        return Err(FAILED.into());
    }
    Ok(())
}

fn segment(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    !(s.is_empty()
        || s.ends_with(['.', ' '])
        || s.starts_with(['.', ' '])
        || s.chars()
            .any(|c| c.is_control() || "<>:/\\|?*\"".contains(c))
        || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("LPT") || stem.starts_with("COM"))
            && stem.ends_with(|c: char| c.is_ascii_digit())))
}

fn add_tree(
    zip: &mut ZipWriter<fs::File>,
    root: &Path,
    dir: &Path,
    depth: u8,
) -> anyhow::Result<()> {
    anyhow::ensure!(depth <= 64);
    for e in fs::read_dir(dir)? {
        let e = e?;
        let path = e.path();
        let kind = e.file_type()?;
        anyhow::ensure!(e.file_name().to_str().is_some_and(segment));
        if kind.is_dir() {
            add_tree(zip, root, &path, depth + 1)?;
            continue;
        }
        anyhow::ensure!(kind.is_file() && path.extension().is_some_and(|s| s == "eml"));
        let mut input = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)?;
        let name = path
            .strip_prefix(root)?
            .to_str()
            .ok_or_else(|| anyhow::anyhow!(FAILED))?;
        let size = input.metadata()?.len();
        space(root, size).map_err(anyhow::Error::msg)?;
        zip.start_file(
            name,
            SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .large_file(size >= u32::MAX as u64)
                .unix_permissions(0o600),
        )?;
        io::copy(&mut input, zip)?;
    }
    Ok(())
}
fn pack(dir: &Path) -> anyhow::Result<()> {
    let file = fs::File::create_new(dir.join("mail.zip"))?;
    let mut zip = ZipWriter::new(file);
    let source = dir.join("eml");
    add_tree(&mut zip, &source, &source, 0)?;
    zip.finish()?.sync_all()?;
    fs::remove_dir_all(source)?;
    Ok(())
}
pub async fn start(
    State(app): State<App>,
    Extension(Owner(owner)): Extension<Owner>,
) -> Result<Code, Code> {
    let mut m = app.mail.lock().await;
    if m.backup.busy || !m.running() {
        return Err(Code::CONFLICT);
    }
    if m.backup.expires > now() && m.backup.owner != owner {
        return Err(Code::CONFLICT);
    }
    let backend = m.handle.as_ref().and_then(|h| h.backend_and_store());
    space(&app.root, 0).map_err(|_| Code::INSUFFICIENT_STORAGE)?;
    clear(&app.root).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
    let dir = app.root.join("exports");
    let source = dir.join("eml");
    fs::create_dir(&dir)
        .and_then(|()| fs::create_dir(&source))
        .map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
    m.backup = Export {
        busy: true,
        owner,
        ..Default::default()
    };
    drop(m);
    app.notify();
    tokio::spawn(async move {
        let (send, mut progress) = tokio::sync::watch::channel(Value::Null);
        let publisher = app.clone();
        let updates = tokio::spawn(async move {
            while progress.changed().await.is_ok() {
                let current = progress.borrow_and_update().clone();
                publisher.mail.lock().await.backup.progress = current;
                publisher.notify();
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        });
        let result = async {
            let stats: BackupStats = if let Some((backend, cache)) = backend {
                backup::export_checked(
                    &*backend,
                    &cache,
                    &source,
                    |p| {
                        send.send_replace(json!({"folder":p.folder,"done":p.done,"total":p.total}));
                    },
                    |size| space(&source, size as u64),
                )
                .await
                .map_err(|_| FAILED)?
            } else {
                #[cfg(not(test))]
                return Err(FAILED);
                #[cfg(test)]
                super::fixture::export(&source, &send).await?
            };
            if !stats.errors.is_empty() || stats.skipped != 0 {
                return Err(
                    "Some messages could not be exported completely. No archive was released.",
                );
            }
            tokio::task::spawn_blocking(move || pack(&dir))
                .await
                .map_err(|_| FAILED)?
                .map_err(|_| FAILED)?;
            Ok(json!(stats))
        }
        .await;
        updates.abort();
        let mut m = app.mail.lock().await;
        let b = &mut m.backup;
        b.busy = false;
        b.progress = Value::Null;
        match result {
            Ok(stats) => {
                b.result = stats;
                b.expires = now() + TTL;
            }
            Err(e) => {
                b.error = Some(e);
                if clear(&app.root).is_err() {
                    b.expires = now();
                }
            }
        }
        app.notify();
    });
    Ok(Code::ACCEPTED)
}

pub async fn download(
    State(app): State<App>,
    Extension(Owner(sid)): Extension<Owner>,
) -> Result<Response, Code> {
    let m = app.mail.lock().await;
    let b = &m.backup;
    if b.owner != sid || b.expires <= now() || b.busy || b.result.is_null() {
        return Err(Code::NOT_FOUND);
    }
    let file = tokio::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(app.root.join("exports/mail.zip"))
        .await
        .map_err(|_| Code::NOT_FOUND)?;
    let len = file.metadata().await.map_err(|_| Code::NOT_FOUND)?.len();
    let stream = ReaderStream::new(file);
    let a = app.clone();
    let body = futures_util::stream::unfold((stream, sid, a), |(mut stream, sid, a)| async move {
        use futures_util::StreamExt;
        if !a.auth.lock().await.valid(&sid) {
            return None;
        }
        stream.next().await.map(|c| (c, (stream, sid, a)))
    });
    Ok((
        [
            ("content-type", "application/zip".to_string()),
            ("content-length", len.to_string()),
            (
                "content-disposition",
                "attachment; filename=tutabridge-mail.zip".to_string(),
            ),
        ],
        axum::body::Body::from_stream(body),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_paths() {
        for s in [
            "..", ".", "a/b", "a\\b", "C:", "x\n", "NUL", "COM3.eml", "end.", "",
        ] {
            assert!(!segment(s));
        }
        assert!(segment("Mail été"));
        let dir = std::env::temp_dir().join(random());
        fs::create_dir_all(dir.join("eml")).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", dir.join("eml/mail.eml")).unwrap();
        assert!(pack(&dir).is_err());
        assert!(space(&dir, u64::MAX).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
