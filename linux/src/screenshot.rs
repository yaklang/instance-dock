use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{Result, YTrayError};
use chrono::Utc;

/// Capture a page screenshot to `directory/<timestamp>.png`.
pub fn capture(debug_port: u16, directory: &Path) -> Result<PathBuf> {
    let page = wait_for_page(debug_port, Duration::from_secs(5))?;
    let png = crate::cdp::capture_png(&page)?;
    let timestamp = Utc::now().format("%Y%m%d-%H%M%S%.3f");
    let path = directory.join(format!("{timestamp}.png"));
    crate::cdp::save_png(&png, &path)?;
    Ok(path)
}

/// Refresh the JPEG thumbnail. Returns `None` while the debug endpoint is not
/// ready yet, which is expected right after launch.
pub fn capture_thumbnail(debug_port: u16, destination: &Path) -> Result<Option<PathBuf>> {
    let Ok(page) = wait_for_page(debug_port, Duration::from_secs(4)) else {
        return Ok(None);
    };
    let jpeg = crate::cdp::capture_thumbnail(&page, 480)?;
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|error| YTrayError::io(parent, error))?;
    }
    std::fs::write(destination, jpeg).map_err(|error| YTrayError::io(destination, error))?;
    Ok(Some(destination.to_path_buf()))
}

/// Wait until a real page (not about:blank) is the preferred target. Chrome
/// briefly reports the startup tab before navigating to the requested URL.
pub fn wait_for_page_url(debug_port: u16, timeout: Duration) -> Option<(String, String)> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if let Some(state) = page_title(debug_port) {
            if !state.1.trim().is_empty() && state.1 != "about:blank" {
                return Some(state);
            }
        }
        if std::time::Instant::now() >= deadline {
            return page_title(debug_port);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn page_title(debug_port: u16) -> Option<(String, String)> {
    let page = crate::cdp::preferred_page(debug_port).ok()?;
    let state = crate::cdp::page_state(&page).ok()?;
    let title = state.title.trim().to_string();
    let url = state.url.trim().to_string();
    if title.is_empty() && url.is_empty() {
        None
    } else {
        Some((title, url))
    }
}

fn wait_for_page(debug_port: u16, timeout: Duration) -> Result<crate::cdp::Target> {
    let deadline = std::time::Instant::now() + timeout;
    let mut last_error = None;
    while std::time::Instant::now() < deadline {
        match crate::cdp::preferred_page(debug_port) {
            Ok(page) => return Ok(page),
            Err(error) => last_error = Some(error),
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(YTrayError::ScreenshotFailed(format!(
        "截图目标尚未就绪：{}",
        last_error
            .map(|error| error.to_string())
            .unwrap_or_else(|| "未知原因".into())
    )))
}

/// Screenshot a specific window region via a whole-desktop capture plus crop.
/// Used by the desktop computer-use tools.
pub fn crop_png(png: &[u8], x: u32, y: u32, width: u32, height: u32) -> Result<Vec<u8>> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|error| YTrayError::ScreenshotFailed(format!("截图解码失败：{error}")))?;
    let (image_width, image_height) = (image.width(), image.height());
    let width = width.min(image_width.saturating_sub(x)).max(1);
    let height = height.min(image_height.saturating_sub(y)).max(1);
    let cropped = image.crop_imm(x, y, width, height);
    let mut output = Vec::new();
    cropped
        .write_to(
            &mut std::io::Cursor::new(&mut output),
            image::ImageFormat::Png,
        )
        .map_err(|error| YTrayError::ScreenshotFailed(format!("截图裁剪失败：{error}")))?;
    Ok(output)
}

pub fn save_bytes(bytes: &[u8], destination: &Path) -> Result<()> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|error| YTrayError::io(parent, error))?;
    }
    std::fs::write(destination, bytes).map_err(|error| YTrayError::io(destination, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_rejects_out_of_bounds_gracefully() {
        let mut image = image::RgbaImage::new(10, 10);
        image.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        let mut png = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let cropped = crop_png(&png, 8, 8, 100, 100).unwrap();
        let decoded = image::load_from_memory(&cropped).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (2, 2));
    }

    #[test]
    fn missing_debug_port_returns_thumbnail_none() {
        let destination = std::env::temp_dir().join("ytray-thumb-none.jpg");
        assert!(capture_thumbnail(1, &destination).unwrap().is_none());
    }
}
