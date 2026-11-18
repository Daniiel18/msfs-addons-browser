//! (16/11) Miniatura de un clip de aterrizaje: la misma imagen que enseña el
//! Explorador de Windows, pedida a Windows una vez y guardada en
//! `<datos>/clip-thumbs/<id>.<ext>`.
//!
//! La miniatura con `<video preload="metadata">` no pintaba nada: los clips
//! llevan su índice (`moov`) al final del archivo y el WebView no llegaba a
//! dibujar ningún fotograma.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, Context};
use windows::core::Interface;
use windows::Graphics::Imaging::{BitmapDecoder, BitmapEncoder};
use windows::Storage::FileProperties::{ThumbnailMode, ThumbnailType};
use windows::Storage::Streams::{DataReader, IRandomAccessStream, InMemoryRandomAccessStream};

/// Lado mayor de la miniatura que se pide a Windows (px).
const SIZE: u32 = 480;
/// De una en una: el Hangar puede pedir varias a la vez.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn ext_of(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/bmp" => "bmp",
        _ => "jpg",
    }
}

fn mime_of(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("png") => "image/png",
        Some("bmp") => "image/bmp",
        _ => "image/jpeg",
    }
}

/// Todo el contenido de un flujo de WinRT.
fn read_all(stream: &IRandomAccessStream) -> anyhow::Result<Vec<u8>> {
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

/// La imagen en JPEG (Windows la da en BMP: diez veces más grande).
fn to_jpeg(image: &IRandomAccessStream) -> anyhow::Result<Vec<u8>> {
    let bitmap = BitmapDecoder::CreateAsync(image)?.get()?.GetSoftwareBitmapAsync()?.get()?;
    let out = InMemoryRandomAccessStream::new()?;
    let encoder = BitmapEncoder::CreateAsync(BitmapEncoder::JpegEncoderId()?, &out)?.get()?;
    encoder.SetSoftwareBitmap(&bitmap)?;
    encoder.FlushAsync()?.get()?;
    read_all(&out.cast()?)
}

/// La miniatura de vídeo según Windows: (bytes, tipo MIME). Bloqueante.
fn from_windows(clip: &Path) -> anyhow::Result<(Vec<u8>, String)> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let result = (|| {
        let file = crate::clip_trim::storage_file(clip)?;
        let thumb = file.GetThumbnailAsyncOverloadDefaultOptions(ThumbnailMode::VideosView, SIZE)?.get()?;
        if thumb.Type()? != ThumbnailType::Image {
            return Err(anyhow!("Windows sólo da el icono del archivo, no un fotograma"));
        }
        let stream: IRandomAccessStream = thumb.cast()?;
        match to_jpeg(&stream) {
            Ok(jpeg) => Ok((jpeg, "image/jpeg".to_string())),
            // Si no se puede convertir, la de Windows tal cual.
            Err(_) => Ok((read_all(&stream)?, thumb.ContentType()?.to_string())),
        }
    })();
    if com {
        unsafe { CoUninitialize() };
    }
    result
}

fn cached(dir: &Path, id: &str) -> Option<PathBuf> {
    ["jpg", "png", "bmp"].iter().map(|e| dir.join(format!("{id}.{e}"))).find(|p| p.is_file())
}

/// Miniatura del clip `id` como `data:` URL; la pide a Windows la primera vez. Bloqueante.
pub fn data_url(dir: &Path, id: &str, clip: &Path) -> anyhow::Result<String> {
    use base64::Engine as _;
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (bytes, mime) = match cached(dir, id) {
        Some(p) => (std::fs::read(&p)?, mime_of(&p).to_string()),
        None => {
            let (bytes, mime) = from_windows(clip).with_context(|| format!("miniatura de {}", clip.display()))?;
            std::fs::create_dir_all(dir)?;
            std::fs::write(dir.join(format!("{id}.{}", ext_of(&mime))), &bytes)?;
            (bytes, mime)
        }
    };
    Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// Borra la miniatura guardada de un clip (al borrar el clip).
pub fn forget(dir: &Path, id: &str) {
    if let Some(p) = cached(dir, id) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Con un clip real: `CLIP=<ruta.mp4> cargo test --lib clip_thumb -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn windows_gives_a_picture_of_a_real_clip() {
        let clip = PathBuf::from(std::env::var("CLIP").expect("CLIP"));
        let dir = tempfile::tempdir().unwrap();
        let url = data_url(dir.path(), "prueba", &clip).unwrap();
        assert!(url.starts_with("data:image/"), "{}", &url[..40.min(url.len())]);
        let saved = cached(dir.path(), "prueba").unwrap();
        let size = std::fs::metadata(&saved).unwrap().len();
        eprintln!("miniatura {} ({} bytes)", saved.display(), size);
        assert!(size > 2_000 && size < 200_000, "una imagen de verdad y ligera: {size} bytes");
        assert!(url.starts_with("data:image/jpeg"));
        // La segunda vez sale de la copia guardada.
        assert_eq!(data_url(dir.path(), "prueba", &clip).unwrap(), url);
        if let Some(out) = std::env::var_os("THUMB_OUT") {
            std::fs::copy(&saved, out).unwrap();
        }
        forget(dir.path(), "prueba");
        assert!(cached(dir.path(), "prueba").is_none());
    }
}
