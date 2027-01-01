use std::{
    io::{Cursor, Read},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use axum::{
    body::{Body, to_bytes},
    http::StatusCode,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, Limits};
use lopdf::{Document, LoadOptions};
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    sync::{OwnedSemaphorePermit, Semaphore},
    time::timeout,
};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, options::DecoderOptions},
};

use crate::{Failure, gemini::Source};

const MAX_BYTES: usize = 5 * 1024 * 1024;
const INVALID_PDF: Failure = Failure(
    StatusCode::UNPROCESSABLE_ENTITY,
    "Choose a readable, unlocked PDF with 1–10 pages.",
);
const INVALID_IMAGE: Failure = Failure(
    StatusCode::UNPROCESSABLE_ENTITY,
    "Choose a readable JPEG or PNG up to 4096 pixels per side, or try a PDF.",
);

pub async fn read(
    body: Body,
    uploads: Arc<Semaphore>,
) -> Result<(Source, OwnedSemaphorePermit), Failure> {
    let permit = uploads.try_acquire_owned().map_err(|_| {
        Failure(
            StatusCode::TOO_MANY_REQUESTS,
            "Please try again in a moment.",
        )
    })?;
    let bytes = timeout(Duration::from_secs(30), to_bytes(body, MAX_BYTES))
        .await
        .map_err(|_| {
            Failure(
                StatusCode::REQUEST_TIMEOUT,
                "Upload timed out. Try a smaller file.",
            )
        })?
        .map_err(|_| {
            Failure(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Choose one file up to 5 MiB.",
            )
        })?;
    if bytes.starts_with(b"%PDF-") {
        timeout(Duration::from_secs(5), validate_pdf(&bytes))
            .await
            .map_err(|_| INVALID_PDF)??;
        let source = Source::Document {
            mime_type: "application/pdf",
            data: STANDARD.encode(bytes),
        };
        return Ok((source, permit));
    }
    tokio::task::spawn_blocking(move || Ok((validate_image(&bytes)?, permit)))
        .await
        .map_err(|_| INVALID_IMAGE)?
}

async fn validate_pdf(bytes: &[u8]) -> Result<(), Failure> {
    let unavailable = || {
        Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "PDF processing is unavailable. Try a photo.",
        )
    };
    let mut command = Command::new("/usr/bin/prlimit");
    command
        .arg(format!("--as={}", 192 * 1024 * 1024))
        .args(["--cpu=3", "--core=0", "--"])
        .arg(std::env::current_exe().map_err(|_| unavailable())?);
    #[cfg(not(test))]
    command.arg("--check-pdf");
    #[cfg(test)]
    command.args(["--ignored", "--exact", "document::check_pdf"]);
    let mut child = command
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| unavailable())?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(bytes)
        .await
        .map_err(|_| INVALID_PDF)?;
    if !child.wait().await.map_err(|_| unavailable())?.success() {
        return Err(INVALID_PDF);
    }
    Ok(())
}

#[cfg_attr(test, test)]
#[cfg_attr(test, ignore = "Subprocess entry point for PDF upload tests")]
pub fn check_pdf() -> anyhow::Result<()> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= MAX_BYTES);
    let options = LoadOptions::with_max_decompressed_size(8 * 1024 * 1024);
    let pdf = Document::load_mem_with_options(&bytes, options)?;
    let count = pdf
        .catalog()
        .and_then(|catalog| catalog.get_deref(b"Pages", &pdf))
        .and_then(|pages| pages.as_dict())
        .and_then(|pages| pages.get_deref(b"Count", &pdf))
        .and_then(|count| count.as_i64())?;
    anyhow::ensure!(
        !pdf.is_encrypted()
            && (1..=10).contains(&count)
            && pdf.page_iter().take(11).count() == count as usize
    );
    Ok(())
}

fn validate_image(bytes: &[u8]) -> Result<Source, Failure> {
    if bytes.starts_with(&[0xff, 0xd8]) {
        let options = DecoderOptions::default()
            .set_max_width(4096)
            .set_max_height(4096)
            .set_strict_mode(true);
        let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
        decoder.decode().map_err(|_| INVALID_IMAGE)?;
        let end = decoder
            .inner_reader()
            .position()
            .map_err(|_| INVALID_IMAGE)? as usize;
        let photo = bytes
            .get(..end)
            .filter(|data| data.ends_with(&[0xff, 0xd9]))
            .ok_or(INVALID_IMAGE)?;
        return Ok(Source::Document {
            mime_type: "image/jpeg",
            data: STANDARD.encode(photo),
        });
    }
    if !bytes.ends_with(b"IEND\xae\x42\x60\x82") {
        return Err(INVALID_IMAGE);
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|_| INVALID_IMAGE)?;
    Ok(Source::Document {
        mime_type: "image/png",
        data: STANDARD.encode(bytes),
    })
}
