use super::*;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS},
    UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible, PW_RENDERFULLCONTENT},
};
pub fn capture(window: HWND, filename: &str, crop: Option<RECT>) -> Result<()> {
    if !unsafe { IsWindowVisible(window) }.as_bool() {
        return fail("Owned window not visible");
    }
    let mut root = RECT::default();
    unsafe {
        GetWindowRect(window, &mut root)?;
    }
    let (width, height) = (root.right - root.left, root.bottom - root.top);
    if width <= 0 || height <= 0 || width > 16384 || height > 16384 {
        return fail("Invalid owned window bounds");
    }
    let region = crop.unwrap_or(root);
    if region.left < root.left
        || region.top < root.top
        || region.right > root.right
        || region.bottom > root.bottom
        || region.right <= region.left
        || region.bottom <= region.top
    {
        return fail("Protocol crop is outside its owned window");
    }
    unsafe {
        let screen = GetDC(Some(window));
        if screen.is_invalid() {
            return fail("Capture device unavailable");
        }
        let dc = CreateCompatibleDC(Some(screen));
        if dc.is_invalid() {
            ReleaseDC(Some(window), screen);
            return fail("Capture context unavailable");
        }
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        if bitmap.is_invalid() {
            let _ = DeleteDC(dc);
            ReleaseDC(Some(window), screen);
            return fail("Capture bitmap unavailable");
        }
        let old = SelectObject(dc, bitmap.into());
        let result = (|| {
            if !PrintWindow(window, dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool() {
                return fail("Window capture failed");
            }
            SelectObject(dc, old);
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;
            let mut pixels = vec![0u8; width as usize * height as usize * 4];
            if GetDIBits(
                dc,
                bitmap,
                0,
                height as u32,
                Some(pixels.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            ) != height
            {
                return fail("Window bitmap read failed");
            }
            for p in pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
            let image = image::RgbaImage::from_raw(width as u32, height as u32, pixels)
                .ok_or("Invalid screenshot bitmap")?;
            let part = image::imageops::crop_imm(
                &image,
                (region.left - root.left) as u32,
                (region.top - root.top) as u32,
                (region.right - region.left) as u32,
                (region.bottom - region.top) as u32,
            )
            .to_image();
            part.save_with_format(filename, image::ImageFormat::Png)
                .map_err(|_| Error::from("Screenshot write failed"))?;
            Ok(())
        })();
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        ReleaseDC(Some(window), screen);
        result
    }
}
